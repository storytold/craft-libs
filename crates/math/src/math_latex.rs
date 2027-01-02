//! LaTeX ↔ math tree (Word's LaTeX equation input and conversion).
//!
//! Input covers the commands people type in equations: `\frac`, `\sqrt[n]{}`, scripts, big
//! operators with limits, `\left…\middle…\right`, matrix and `cases`/`aligned` environments,
//! accents, `\overbrace`/`\underbrace`, `\text`/`\mathrm`/`\mathbf`/`\mathbb`…, function names,
//! spacing, colour (`\color`, `\textcolor`) and every named symbol in [`crate::math_symbols`].
//! Unknown commands stay as text; [`parse_latex_checked`] reports them and the other input the
//! tree can't carry.

use std::cell::RefCell;

use crate::math::{
    Arg, ColJc, FracKind, MAX_DEPTH, MNode, MRun, MScr, MSty, ScriptKind, WRAP_DEPTH, any_too_deep, is_nary_char, math_class, merge_runs, too_deep,
};
use crate::math_linear::{FUNCTION_NAMES, map_args};
use crate::math_symbols::{name_of, symbol};
use crate::rgb::Rgb;

#[derive(Clone, Debug, PartialEq)]
enum Tok {
    Cmd(String),
    Open,
    Close,
    Sup,
    Sub,
    Amp,
    Row,
    Ch(char),
}

/// Commands whose `{…}` argument is text, where spaces are part of the content.
const TEXT_COMMANDS: &[&str] = &["text", "textrm", "mbox", "hbox", "textnormal", "textbf", "textit", "emph", "textsf", "tag"];

/// The most characters of input the reader tokenizes; the rest is dropped.
const MAX_INPUT_CHARS: usize = 20_000;

/// The tokens of the first [`MAX_INPUT_CHARS`] characters, and whether input was left out.
fn tokenize(s: &str) -> (Vec<Tok>, bool) {
    let cs: Vec<char> = s.chars().take(MAX_INPUT_CHARS).collect();
    let cut = s.chars().nth(MAX_INPUT_CHARS).is_some();
    let mut out = Vec::new();
    let mut i = 0;
    // A text command was just read: its `{` starts text, where spaces count (#448).
    let mut text_next = false;
    // Brace depth inside a text argument.
    let mut text_depth: Option<u32> = None;
    while let Some(&c) = cs.get(i) {
        i += 1;
        // A percent reached here starts a comment; the backslash branch reads an escaped percent.
        if c == '%' {
            while cs.get(i).is_some_and(|c| !matches!(c, '\r' | '\n')) {
                i += 1;
            }
            if cs.get(i) == Some(&'\r') {
                i += 1;
            }
            if cs.get(i) == Some(&'\n') {
                i += 1;
            }
            while matches!(cs.get(i), Some(' ' | '\t')) {
                i += 1;
            }
            continue;
        }
        if text_depth.is_some() && matches!(c, ' ' | '\t' | '\n' | '\r') {
            // A run of white space is one space, as in LaTeX.
            if out.last() != Some(&Tok::Ch(' ')) {
                out.push(Tok::Ch(' '));
            }
            continue;
        }
        let was_text_next = std::mem::take(&mut text_next);
        match c {
            '\\' => {
                let start = i;
                while cs.get(i).is_some_and(char::is_ascii_alphabetic) {
                    i += 1;
                }
                if i == start {
                    match cs.get(i) {
                        Some('\\') => {
                            i += 1;
                            out.push(Tok::Row);
                        }
                        Some(&c) => {
                            i += 1;
                            out.push(Tok::Cmd(c.to_string()));
                        }
                        None => {}
                    }
                } else {
                    let name: String = cs.get(start..i).unwrap_or(&[]).iter().collect();
                    text_next = text_depth.is_none() && TEXT_COMMANDS.contains(&name.as_str());
                    out.push(Tok::Cmd(name));
                }
            }
            '{' => {
                text_depth = match text_depth {
                    Some(d) => Some(d.saturating_add(1)),
                    None if was_text_next => Some(0),
                    None => None,
                };
                out.push(Tok::Open);
            }
            '}' => {
                text_depth = match text_depth {
                    Some(0) | None => None,
                    Some(d) => Some(d.saturating_sub(1)),
                };
                out.push(Tok::Close);
            }
            '^' => out.push(Tok::Sup),
            '_' => out.push(Tok::Sub),
            '&' => out.push(Tok::Amp),
            // White space (or `*` on `\tag*{…}`) between a text command and its `{` doesn't end the wait.
            ' ' | '\t' | '\n' | '\r' => text_next = was_text_next,
            '*' if was_text_next => {
                text_next = true;
                out.push(Tok::Ch('*'));
            }
            '~' => out.push(Tok::Ch('\u{A0}')),
            c => out.push(Tok::Ch(c)),
        }
    }
    (out, cut)
}

/// Parse LaTeX math into nodes. Never fails.
pub fn parse_latex(s: &str) -> Arg {
    parse(s).0
}

/// Parse LaTeX math into nodes, or name the first input the tree can't carry: an unknown
/// command or environment, a text size command (`\large`), a script style (`\scriptstyle`),
/// a link (`\href`), a colour that is unknown or translucent, a colour over a radical sign, or input past the length limit. The name is a
/// sentence subject ("The link \href"), for the caller's message. [`parse_latex`] reads the same input and keeps going.
pub fn parse_latex_checked(s: &str) -> Result<Arg, String> {
    match parse(s) {
        (nodes, None) => Ok(nodes),
        (_, Some(lost)) => Err(lost),
    }
}

/// The nodes, and the first input they don't carry.
fn parse(s: &str) -> (Arg, Option<String>) {
    let (t, cut) = tokenize(s);
    let mut p = Lp { t, i: 0, depth: 0, lost: RefCell::new(None), pending_color: None, row_tags: Some(Vec::new()) };
    let mut out = Vec::new();
    while p.i < p.t.len() {
        out.extend(p.seq(false));
        // A stray `}` or `&`/`\\` at the top level.
        match p.t.get(p.i) {
            Some(Tok::Amp) => out.push(run("&")),
            Some(Tok::Row) => {}
            Some(Tok::Close) => {}
            _ => {}
        }
        p.i += 1;
    }
    if let Some(tags) = p.row_tags.take() {
        out.extend(tags);
    }
    if cut {
        // Past everything read, so an earlier loss is still the first.
        p.lose(format!("The input past {MAX_INPUT_CHARS} characters"));
    }
    let out = merge_runs(out);
    if crate::math::has_number_mark(&out) {
        return (vec![MNode::EqArr { rows: vec![out] }], p.lost.into_inner());
    }
    (out, p.lost.into_inner())
}

fn run(t: &str) -> MNode {
    MNode::Run(MRun::new(t))
}

struct Lp {
    t: Vec<Tok>,
    i: usize,
    depth: usize,
    /// The first input the nodes don't carry ([`parse_latex_checked`]).
    lost: RefCell<Option<String>>,
    /// A `\color` an argument-taking command read ahead; the enclosing `seq` colours the rest of
    /// its group with it.
    pending_color: Option<Rgb>,
    /// Deferred `\tag` / `\tag*` nodes collected anywhere in the current equation row and appended
    /// after the row's content (none inside matrices or optional arguments).
    row_tags: Option<Vec<MNode>>,
}

impl Lp {
    fn lose(&self, what: String) {
        self.lost.borrow_mut().get_or_insert(what);
    }

    fn peek(&self) -> Option<&Tok> {
        self.t.get(self.i)
    }

    /// A sequence up to `}` (in a group), `&`, `\\`, `\right`, `\middle` or `\end`.
    fn seq(&mut self, in_group: bool) -> Arg {
        self.depth += 1;
        let mut out: Arg = Vec::new();
        let mut color = None;
        if self.depth > MAX_DEPTH {
            self.i = self.t.len();
            self.depth -= 1;
            return out;
        }
        // A colour read ahead before this group started belongs to the group around it.
        let outer_pending = self.pending_color.take();
        while let Some(tok) = self.peek().cloned() {
            if let Some(c) = self.pending_color.take() {
                color = Some(c);
            }
            match tok {
                Tok::Close if in_group => break,
                Tok::Close | Tok::Amp | Tok::Row => break,
                Tok::Cmd(ref c) if matches!(c.as_str(), "right" | "middle" | "end") => break,
                Tok::Sup | Tok::Sub => {
                    self.i += 1;
                    let s = paint_if_set(self.arg(), color, &self.lost);
                    if out.last().is_some_and(too_deep) {
                        // Too deep to wrap (`x^1^1^1…`): the operator is dropped, the script kept.
                        out.extend(s);
                    } else {
                        let base = out.pop();
                        out.push(script(base, tok == Tok::Sup, s));
                    }
                }
                // `\color` colours the rest of its group, inside runs coloured already keeping theirs.
                Tok::Cmd(ref c) if c == "color" => {
                    self.i += 1;
                    color = self.color_arg().or(color);
                }
                Tok::Cmd(ref c) if c == "limits" || c == "nolimits" || c == "displaystyle" || c == "textstyle" => {
                    self.i += 1;
                    if c == "nolimits"
                        && let Some(MNode::Nary { lim_loc, .. }) = out.last_mut()
                    {
                        *lim_loc = Some(crate::math::LimLoc::SubSup);
                    }
                    if c == "limits"
                        && let Some(MNode::Nary { lim_loc, .. }) = out.last_mut()
                    {
                        *lim_loc = Some(crate::math::LimLoc::UndOvr);
                    }
                }
                Tok::Cmd(ref c) if c == "tag" && self.row_tags.is_some() => {
                    self.i += 1;
                    let _ = self.defer_tag(color);
                }
                _ => {
                    out.extend(paint_if_set(self.atom(), color, &self.lost));
                }
            }
        }
        self.depth -= 1;
        self.pending_color = outer_pending;
        // Big operators take the following term as their operand.
        nary_operands(out, self.depth)
    }

    /// Read the `\color` declarations next, for a command that looks for a script or an operand
    /// after them. The last colour that is known colours what the command reads after it, and
    /// the enclosing `seq` keeps it for the rest of its group.
    fn color_decls(&mut self) -> Option<Rgb> {
        let mut found = None;
        while matches!(self.peek(), Some(Tok::Cmd(c)) if c == "color") {
            self.i += 1;
            found = self.color_arg().or(found);
        }
        if found.is_some() {
            self.pending_color = found;
        }
        found
    }

    /// The end of the sequence being read: no more input, or the `}`, `&`, `\\`, `\right`,
    /// `\middle` or `\end` that closes it. A command without its argument leaves it for the
    /// sequence.
    fn at_seq_end(&self) -> bool {
        match self.peek() {
            None | Some(Tok::Close | Tok::Amp | Tok::Row) => true,
            Some(Tok::Cmd(c)) => matches!(c.as_str(), "right" | "middle" | "end"),
            Some(_) => false,
        }
    }

    /// A command argument: a `{group}` or one token.
    fn arg(&mut self) -> Arg {
        if self.at_seq_end() {
            return Vec::new();
        }
        match self.peek() {
            Some(Tok::Open) => {
                self.i += 1;
                let g = self.seq(true);
                if self.peek() == Some(&Tok::Close) {
                    self.i += 1;
                }
                g
            }
            Some(_) => self.atom(),
            None => Vec::new(),
        }
    }

    /// `[optional]` argument.
    fn opt(&mut self) -> Option<Arg> {
        if self.peek() != Some(&Tok::Ch('[')) {
            return None;
        }
        self.i += 1;
        let mut toks = Vec::new();
        let mut level = 0i32;
        while let Some(t) = self.peek().cloned() {
            self.i += 1;
            match t {
                Tok::Ch(']') if level == 0 => break,
                Tok::Open => level += 1,
                Tok::Close => level -= 1,
                _ => {}
            }
            toks.push(t);
        }
        let mut p = Lp { t: toks, i: 0, depth: self.depth, lost: RefCell::new(None), pending_color: None, row_tags: None };
        let a = p.seq(false);
        if let Some(lost) = p.lost.into_inner() {
            self.lose(lost);
        }
        Some(a)
    }

    /// The colour of `\color` or `\textcolor`: `[model]{spec}`. `None`, and the colour lost,
    /// when it is unknown or translucent.
    fn color_arg(&mut self) -> Option<Rgb> {
        let mut model = None;
        if self.peek() == Some(&Tok::Ch('[')) {
            self.i += 1;
            let mut m = String::new();
            while let Some(Tok::Ch(c)) = self.peek().cloned() {
                self.i += 1;
                if c == ']' {
                    break;
                }
                m.push(c);
            }
            model = Some(m);
        }
        let spec = self.raw_arg(false);
        match latex_color(model.as_deref(), spec.trim()) {
            Ok(c) => Some(c),
            Err(lost) => {
                self.lose(lost);
                None
            }
        }
    }

    /// The text of a `{…}` argument. For displayed text, report commands not converted to symbols.
    fn raw_arg(&mut self, report_lost: bool) -> String {
        let mut s = String::new();
        if self.peek() != Some(&Tok::Open) {
            if let Some(Tok::Ch(c)) = self.peek().cloned() {
                self.i += 1;
                s.push(c);
            }
            return s;
        }
        self.i += 1;
        let mut level = 0i32;
        // The previous token was a control word (`\backslash{}`: the empty braces end its name).
        let mut after_word = false;
        while let Some(t) = self.peek().cloned() {
            self.i += 1;
            let was_word = std::mem::replace(&mut after_word, matches!(&t, Tok::Cmd(c) if c.chars().all(|c| c.is_ascii_alphabetic())));
            match t {
                Tok::Close if level == 0 => break,
                Tok::Open if was_word && self.peek() == Some(&Tok::Close) => self.i += 1,
                Tok::Open => {
                    level += 1;
                    s.push('{');
                }
                Tok::Close => {
                    level -= 1;
                    s.push('}');
                }
                Tok::Ch(c) => s.push(c),
                Tok::Cmd(c) if report_lost && c == "nobreakspace" => s.push('\u{A0}'),
                Tok::Cmd(c) => {
                    if c.chars().all(|c| c.is_ascii_alphabetic()) {
                        match symbol(&c) {
                            Some(sym) => s.push(sym),
                            None => {
                                if report_lost {
                                    self.lose(unknown_command(&c));
                                }
                                s.push_str(&c);
                            }
                        }
                    } else {
                        if report_lost && !matches!(c.as_str(), "{" | "}" | "%" | "$" | "#" | "&" | "_" | "~" | " ") {
                            self.lose(unknown_command(&c));
                        }
                        s.push_str(&c);
                    }
                }
                Tok::Sup => s.push('^'),
                Tok::Sub => s.push('_'),
                Tok::Amp => s.push('&'),
                Tok::Row => s.push('\n'),
            }
        }
        s
    }

    /// A delimiter after `\left`, `\right`, `\middle`, `\big…`.
    fn delim(&mut self) -> Option<char> {
        let t = self.peek().cloned()?;
        self.i += 1;
        match t {
            Tok::Ch('.') => None,
            Tok::Ch(c) => Some(c),
            Tok::Cmd(c) => match c.as_str() {
                "{" => Some('{'),
                "}" => Some('}'),
                "|" => Some('‖'),
                other => {
                    let d = symbol(other);
                    if d.is_none() {
                        self.lose(unknown_command(other));
                    }
                    d
                }
            },
            _ => None,
        }
    }

    fn atom(&mut self) -> Arg {
        if self.depth > MAX_DEPTH {
            self.i = self.t.len();
            return Vec::new();
        }
        self.depth += 1;
        let out = self.atom_inner();
        self.depth -= 1;
        out
    }

    fn atom_inner(&mut self) -> Arg {
        let Some(t) = self.peek().cloned() else { return Vec::new() };
        self.i += 1;
        match t {
            Tok::Open => {
                let g = self.seq(true);
                if self.peek() == Some(&Tok::Close) {
                    self.i += 1;
                }
                g
            }
            Tok::Ch(c) => vec![run(&c.to_string())],
            Tok::Close | Tok::Amp | Tok::Row | Tok::Sup | Tok::Sub => Vec::new(),
            Tok::Cmd(c) => self.command(&c),
        }
    }

    fn command(&mut self, c: &str) -> Arg {
        let styled = |a: Arg, sty: Option<MSty>, scr: MScr, nor: bool| -> Arg { restyle(a, sty, scr, nor) };
        let one = |n: MNode| vec![n];
        match c {
            "frac" | "dfrac" | "tfrac" | "cfrac" => {
                let num = self.arg();
                let den = self.arg();
                one(MNode::Frac { kind: FracKind::Bar, num, den })
            }
            "genfrac" => {
                let beg = delim_arg(&self.arg());
                let end = delim_arg(&self.arg());
                let thickness = self.arg();
                let _style = self.arg();
                let num = self.arg();
                let den = self.arg();
                let kind = if is_zero_length(&thickness) { FracKind::NoBar } else { FracKind::Bar };
                let frac = MNode::Frac { kind, num, den };
                if beg.is_none() && end.is_none() {
                    one(frac)
                } else {
                    one(MNode::Delim { beg, end, sep: None, grow: true, shp_match: false, elems: vec![vec![frac]] })
                }
            }
            "binom" | "dbinom" | "tbinom" => {
                let n = self.arg();
                let k = self.arg();
                one(MNode::Delim {
                    beg: Some('('),
                    end: Some(')'),
                    sep: None,
                    grow: true,
                    shp_match: false,
                    elems: vec![vec![MNode::Frac { kind: FracKind::NoBar, num: n, den: k }]],
                })
            }
            "sqrt" => {
                let deg = self.opt().unwrap_or_default();
                let e = self.arg();
                one(MNode::Rad { deg_hide: deg.is_empty(), deg, e })
            }
            "left" => {
                let beg = self.delim();
                let mut elems = vec![self.seq(false)];
                let mut sep = None;
                let mut end = None;
                while let Some(Tok::Cmd(k)) = self.peek().cloned() {
                    self.i += 1;
                    if k == "middle" {
                        sep = self.delim().or(Some('|'));
                        elems.push(self.seq(false));
                    } else {
                        if k == "right" {
                            end = self.delim();
                        }
                        break;
                    }
                }
                one(MNode::Delim { beg, end, sep, grow: true, shp_match: false, elems })
            }
            "bigl" | "Bigl" | "biggl" | "Biggl" | "bigr" | "Bigr" | "biggr" | "Biggr" | "big" | "Big" | "bigg" | "Bigg" => {
                self.delim().map(|d| vec![run(&d.to_string())]).unwrap_or_default()
            }
            "begin" => {
                let env = self.raw_arg(false);
                self.environment(env.trim())
            }
            "text" | "textrm" | "mbox" | "hbox" | "textnormal" => {
                let t = self.raw_arg(true);
                one(MNode::Run(MRun { text: t, nor: true, sty: Some(MSty::Plain), ..Default::default() }))
            }
            "textbf" => {
                let t = self.raw_arg(true);
                one(MNode::Run(MRun { text: t, nor: true, sty: Some(MSty::Bold), ..Default::default() }))
            }
            "textit" | "emph" => {
                let t = self.raw_arg(true);
                one(MNode::Run(MRun { text: t, nor: true, sty: Some(MSty::Italic), ..Default::default() }))
            }
            "textsf" => {
                let t = self.raw_arg(true);
                one(MNode::Run(MRun { text: t, nor: true, sty: Some(MSty::Plain), scr: MScr::SansSerif, ..Default::default() }))
            }
            // MathLive's absolute value, upright constants and differential.
            "abs" => {
                let e = self.arg();
                one(MNode::Delim { beg: Some('|'), end: Some('|'), sep: None, grow: true, shp_match: false, elems: vec![e] })
            }
            "differentialD" => vec![run("d")],
            "exponentialE" => vec![MNode::Run(MRun::plain("e"))],
            "imaginaryI" => vec![MNode::Run(MRun::plain("i"))],
            "operatorname" => {
                let starred = self.peek() == Some(&Tok::Ch('*'));
                if starred {
                    self.i += 1;
                }
                let t = self.raw_arg(true);
                let name = vec![MNode::Run(MRun::plain(t))];
                let color = self.defer_leading_tags(None);
                if starred && self.peek() == Some(&Tok::Sub) {
                    self.i += 1;
                    let lim = paint_if_set(self.arg(), color, &self.lost);
                    vec![MNode::Lim { upper: false, e: name, lim }]
                } else {
                    self.apply(name, color)
                }
            }
            "tag" => self.defer_tag(None),
            "mathrm" | "rm" => {
                let a = self.arg();
                styled(a, Some(MSty::Plain), MScr::Roman, false)
            }
            // `\pmb`, "poor man's bold", is bold.
            "mathbf" | "bf" | "pmb" => {
                let a = self.arg();
                styled(a, Some(MSty::Bold), MScr::Roman, false)
            }
            "mathnormal" => self.arg(),
            // The tree infers math classes from the contents of these wrappers.
            "mathord" | "mathop" | "mathbin" | "mathrel" | "mathopen" | "mathclose" | "mathpunct" | "mathinner" => {
                let a = self.arg();
                // `\color` between the wrapper and its script doesn't split the wrapper.
                self.color_decls();
                if a.len() > 1 && matches!(self.peek(), Some(Tok::Sup | Tok::Sub)) { one(group(a)) } else { a }
            }
            "mathit" => {
                let a = self.arg();
                styled(a, Some(MSty::Italic), MScr::Roman, false)
            }
            "boldsymbol" | "bm" => {
                let a = self.arg();
                styled(a, Some(MSty::BoldItalic), MScr::Roman, false)
            }
            "mathbb" => {
                let a = self.arg();
                styled(a, None, MScr::DoubleStruck, false)
            }
            "mathcal" | "mathscr" => {
                let a = self.arg();
                styled(a, None, MScr::Script, false)
            }
            "mathfrak" => {
                let a = self.arg();
                styled(a, None, MScr::Fraktur, false)
            }
            "mathsf" => {
                let a = self.arg();
                styled(a, None, MScr::SansSerif, false)
            }
            "mathtt" => {
                let a = self.arg();
                styled(a, None, MScr::Monospace, false)
            }
            "textcolor" => {
                let color = self.color_arg();
                let a = self.arg();
                paint_if_set(a, color, &self.lost)
            }
            "overline" => one(MNode::Bar { top: true, e: self.arg() }),
            "underline" => one(MNode::Bar { top: false, e: self.arg() }),
            "boxed" | "fbox" => one(MNode::BorderBox { hide: [false; 4], strike: [false; 4], e: self.arg() }),
            "phantom" => one(MNode::Phant { show: false, zero_wid: false, zero_asc: false, zero_desc: false, e: self.arg() }),
            "overbrace" | "underbrace" | "overparen" | "underparen" | "overbracket" | "underbracket" => {
                let top = c.starts_with("over");
                let chr = match c {
                    "overbrace" => '⏞',
                    "underbrace" => '⏟',
                    "overparen" => '⏜',
                    "underparen" => '⏝',
                    "overbracket" => '⎴',
                    _ => '⎵',
                };
                let e = self.arg();
                let g = MNode::GroupChr { chr, top, e };
                let want = if top { Tok::Sup } else { Tok::Sub };
                let color = self.color_decls();
                if self.peek() == Some(&want) {
                    self.i += 1;
                    let lim = paint_if_set(self.arg(), color, &self.lost);
                    one(MNode::Lim { upper: top, e: vec![g], lim })
                } else {
                    one(g)
                }
            }
            "underleftarrow" | "underrightarrow" | "underleftrightarrow" => {
                let chr = match c {
                    "underleftarrow" => '←',
                    "underrightarrow" => '→',
                    _ => '↔',
                };
                one(MNode::GroupChr { chr, top: false, e: self.arg() })
            }
            "stackrel" | "overset" => {
                let over = self.arg();
                let base = self.arg();
                one(MNode::Lim { upper: true, e: base, lim: over })
            }
            "underset" => {
                let under = self.arg();
                let base = self.arg();
                one(MNode::Lim { upper: false, e: base, lim: under })
            }
            "hat" | "widehat" | "tilde" | "widetilde" | "dot" | "ddot" | "dddot" | "check" | "breve" | "acute" | "grave" | "vec" | "bar"
            | "overrightarrow" | "overleftarrow" | "overleftrightarrow" | "mathring" => {
                let chr = match c {
                    "hat" | "widehat" => '\u{302}',
                    "tilde" | "widetilde" => '\u{303}',
                    "dot" => '\u{307}',
                    "ddot" => '\u{308}',
                    "dddot" => '\u{20DB}',
                    "check" => '\u{30C}',
                    "breve" => '\u{306}',
                    "acute" => '\u{301}',
                    "grave" => '\u{300}',
                    "bar" => '\u{305}',
                    "overleftarrow" => '\u{20D6}',
                    "overleftrightarrow" => '\u{20E1}',
                    "mathring" => '\u{30A}',
                    _ => '\u{20D7}',
                };
                one(MNode::Acc { chr, e: self.arg() })
            }
            "," | "thinspace" => vec![run("\u{2009}")],
            ":" | ">" | "medspace" => vec![run("\u{205F}")],
            ";" | "thickspace" => vec![run("\u{2005}")],
            "!" | "negthinspace" => Vec::new(),
            " " => vec![run(" ")],
            "nobreakspace" => vec![run("\u{A0}")],
            "qquad" => vec![run("\u{2003}\u{2003}")],
            "{" | "}" | "%" | "$" | "#" | "&" | "_" => {
                // Escaped characters (a literal `#` must not number the equation).
                let mut r = MRun::new(c);
                r.lit = c == "#";
                vec![MNode::Run(r)]
            }
            "|" => vec![run("‖")],
            name if FUNCTION_NAMES.contains(&name) => {
                let plain = vec![MNode::Run(MRun::plain(name))];
                let limits = matches!(name, "lim" | "liminf" | "limsup" | "max" | "min" | "sup" | "inf" | "det" | "gcd" | "Pr");
                let color = self.defer_leading_tags(None);
                let named = if limits && self.peek() == Some(&Tok::Sub) {
                    self.i += 1;
                    let lim = paint_if_set(self.arg(), color, &self.lost);
                    vec![MNode::Lim { upper: false, e: plain, lim }]
                } else if matches!(self.peek(), Some(Tok::Sup) | Some(Tok::Sub)) {
                    let sup = self.peek() == Some(&Tok::Sup);
                    self.i += 1;
                    let s = paint_if_set(self.arg(), color, &self.lost);
                    vec![script(Some(MNode::Run(MRun::plain(name))), sup, s)]
                } else {
                    plain
                };
                self.apply(named, color)
            }
            name => match symbol(name) {
                Some(ch) if is_nary_char(ch) => vec![MNode::Nary {
                    chr: ch,
                    lim_loc: None,
                    grow: false,
                    sub_hide: true,
                    sup_hide: true,
                    sub: Vec::new(),
                    sup: Vec::new(),
                    e: Vec::new(),
                }],
                Some(ch) => vec![run(&ch.to_string())],
                None => {
                    self.lose(unknown_command(name));
                    vec![run(&format!("\\{name}"))]
                }
            },
        }
    }

    /// Defer any leading `\tag` / `\tag*` tokens (and read intervening `\color` declarations)
    /// when `row_tags` is active, returning the active colour.
    fn defer_leading_tags(&mut self, mut color: Option<Rgb>) -> Option<Rgb> {
        color = self.color_decls().or(color);
        while self.row_tags.is_some() && matches!(self.peek(), Some(Tok::Cmd(c)) if c == "tag") {
            self.i += 1;
            let _ = self.defer_tag(color);
            color = self.color_decls().or(color);
        }
        color
    }

    /// A function name applied to the next atom (with its scripts).
    /// `color` is the `\color` read after the name: it colours the scripts and the operand.
    fn apply(&mut self, name: Arg, color: Option<Rgb>) -> Arg {
        let mut color = self.defer_leading_tags(color);
        // `\textcolor{red}{\sin}x`: the `}` ends the group, it is not the operand.
        if self.at_seq_end() {
            return name;
        }
        let mut e = paint_if_set(self.atom(), color, &self.lost);
        loop {
            // The operand may have read a declaration itself (`\sin\mathord{ab}\color{red}^2`).
            self.color_decls();
            color = self.pending_color.or(color);
            let Some(t @ (Tok::Sup | Tok::Sub)) = self.peek().cloned() else { break };
            self.i += 1;
            let s = paint_if_set(self.arg(), color, &self.lost);
            if any_too_deep(&e) {
                e.extend(s);
                continue;
            }
            let base = if e.len() == 1 { e.pop() } else { Some(group(std::mem::take(&mut e))) };
            e.push(script(base, t == Tok::Sup, s));
        }
        if e.is_empty() {
            return name;
        }
        vec![MNode::Func { name, e }]
    }

    /// Parse `\tag{…}` / `\tag*{…}` after `\tag`, deferring it to the current row's end when
    /// `row_tags` is active. A second tag on the same row is kept as literal text (never dropped)
    /// and reported to [`parse_latex_checked`].
    fn defer_tag(&mut self, color: Option<Rgb>) -> Arg {
        let starred = self.peek() == Some(&Tok::Ch('*'));
        if starred {
            self.i += 1;
        }
        let t = self.raw_arg(true);
        let num_str = if starred { format!("#{t}") } else { format!("# ({t})") };
        let mut r = MRun::new(num_str);
        r.lit = false;
        if let Some(has_tag) = self.row_tags.as_ref().map(|t| !t.is_empty()) {
            if has_tag {
                self.lose("A second \\tag in the same row".into());
                r.lit = true;
            }
            let painted = paint_if_set(vec![MNode::Run(r)], color, &self.lost);
            if let Some(tags) = self.row_tags.as_mut() {
                tags.extend(painted);
            }
            Vec::new()
        } else {
            vec![MNode::Run(r)]
        }
    }

    fn environment(&mut self, env: &str) -> Arg {
        let base = env.trim_end_matches('*');
        // Keep the permissive equation-array fallback, but do not claim it represents an unknown environment.
        if !matches!(
            base,
            "matrix"
                | "pmatrix"
                | "bmatrix"
                | "Bmatrix"
                | "vmatrix"
                | "Vmatrix"
                | "smallmatrix"
                | "array"
                | "tabular"
                | "cases"
                | "dcases"
                | "rcases"
                | "aligned"
                | "align"
                | "gathered"
                | "gather"
                | "equation"
                | "split"
                | "multline"
                | "flalign"
                | "eqnarray"
                | "displaymath"
                | "math"
        ) {
            self.lose(format!("The environment {env}"));
        }
        let mut col_jc = Vec::new();
        if base == "array" || base == "tabular" {
            let _ = self.opt();
            let spec = self.raw_arg(false);
            for ch in spec.chars() {
                match ch {
                    'l' | 'L' => col_jc.push(ColJc::Left),
                    'r' | 'R' => col_jc.push(ColJc::Right),
                    'c' | 'C' => col_jc.push(ColJc::Center),
                    _ => {}
                }
            }
        } else if base == "aligned" {
            let _ = self.opt();
        }
        let is_matrix = matches!(base, "matrix" | "pmatrix" | "bmatrix" | "Bmatrix" | "vmatrix" | "Vmatrix" | "smallmatrix" | "array" | "tabular");
        let outer_tags = self.row_tags.take();
        // Rows of `&`-separated cells up to `\end{…}`.
        let mut rows: Vec<Vec<Arg>> = vec![vec![]];
        let mut row_tag_lists: Vec<Vec<MNode>> = vec![Vec::new()];
        if !is_matrix {
            self.row_tags = Some(Vec::new());
        }
        loop {
            let cell = self.seq(false);
            if let Some(r) = rows.last_mut() {
                r.push(cell);
            }
            match self.peek().cloned() {
                Some(Tok::Amp) => self.i += 1,
                Some(Tok::Row) => {
                    self.i += 1;
                    if !is_matrix
                        && let Some(tags) = self.row_tags.replace(Vec::new())
                        && let Some(slot) = row_tag_lists.last_mut()
                    {
                        *slot = tags;
                    }
                    rows.push(vec![]);
                    row_tag_lists.push(Vec::new());
                }
                Some(Tok::Cmd(k)) if k == "end" => {
                    self.i += 1;
                    let _ = self.raw_arg(false);
                    break;
                }
                Some(Tok::Close) => self.i += 1,
                Some(_) => self.i += 1,
                None => break,
            }
        }
        if !is_matrix
            && let Some(tags) = self.row_tags.take()
            && let Some(slot) = row_tag_lists.last_mut()
        {
            *slot = tags;
        }
        self.row_tags = outer_tags;
        // A trailing `\\` leaves an empty last row.
        if rows.len() > 1 && rows.last().is_some_and(|r| r.iter().all(|c| c.is_empty())) && row_tag_lists.last().is_some_and(Vec::is_empty) {
            rows.pop();
            row_tag_lists.pop();
        }
        let delims = match base {
            "pmatrix" => Some((Some('('), Some(')'))),
            "bmatrix" => Some((Some('['), Some(']'))),
            "Bmatrix" => Some((Some('{'), Some('}'))),
            "vmatrix" => Some((Some('|'), Some('|'))),
            "Vmatrix" => Some((Some('‖'), Some('‖'))),
            _ => None,
        };
        let wrap = |inner: MNode, beg: Option<char>, end: Option<char>| MNode::Delim {
            beg,
            end,
            sep: None,
            grow: true,
            shp_match: false,
            elems: vec![vec![inner]],
        };
        let eq_rows = |rows: Vec<Vec<Arg>>, tag_lists: Vec<Vec<MNode>>| -> Vec<Arg> {
            rows.into_iter()
                .zip(tag_lists)
                .map(|(cells, tags)| {
                    let mut row = join_cells(cells);
                    row.extend(tags);
                    merge_runs(row)
                })
                .collect()
        };
        match base {
            "matrix" | "pmatrix" | "bmatrix" | "Bmatrix" | "vmatrix" | "Vmatrix" | "smallmatrix" | "array" | "tabular" => {
                let m = MNode::Matrix { rows, col_jc };
                match delims {
                    Some((b, e)) => vec![wrap(m, b, e)],
                    None => vec![m],
                }
            }
            "cases" | "dcases" => {
                let eq = MNode::EqArr { rows: eq_rows(rows, row_tag_lists) };
                vec![wrap(eq, Some('{'), None)]
            }
            "rcases" => {
                let eq = MNode::EqArr { rows: eq_rows(rows, row_tag_lists) };
                vec![wrap(eq, None, Some('}'))]
            }
            _ => vec![MNode::EqArr { rows: eq_rows(rows, row_tag_lists) }],
        }
    }
}

/// Cells of an aligned row joined with `&` alignment marks.
fn join_cells(cells: Vec<Arg>) -> Arg {
    let mut out = Vec::new();
    for (i, c) in cells.into_iter().enumerate() {
        if i > 0 {
            out.push(run("&"));
        }
        out.extend(c);
    }
    merge_runs(out)
}

fn group(a: Arg) -> MNode {
    MNode::Delim { beg: None, end: None, sep: None, grow: true, shp_match: false, elems: vec![a] }
}

fn script(base: Option<MNode>, sup: bool, s: Arg) -> MNode {
    match base {
        Some(MNode::Nary { chr, lim_loc, grow, sub_hide, sup_hide, sub, sup: sp, e }) if e.is_empty() => {
            if sup {
                MNode::Nary { chr, lim_loc, grow, sub_hide, sup_hide: false, sub, sup: s, e }
            } else {
                MNode::Nary { chr, lim_loc, grow, sub_hide: false, sup_hide, sub: s, sup: sp, e }
            }
        }
        Some(MNode::Script { kind: ScriptKind::Sub, base, sub, .. }) if sup => MNode::Script { kind: ScriptKind::SubSup, base, sub, sup: s },
        Some(MNode::Script { kind: ScriptKind::Sup, base, sup: sp, .. }) if !sup => MNode::Script { kind: ScriptKind::SubSup, base, sub: s, sup: sp },
        b => {
            let base = b.map(|b| vec![b]).unwrap_or_default();
            if sup {
                MNode::Script { kind: ScriptKind::Sup, base, sub: Vec::new(), sup: s }
            } else {
                MNode::Script { kind: ScriptKind::Sub, base, sub: s, sup: Vec::new() }
            }
        }
    }
}

/// Big operators without an operand take the atoms after them up to a relation or binary operator.
/// `depth` is how deep the operators already sit; past [`WRAP_DEPTH`] they stay without operand
/// (`\sum\sum\sum…` must not nest once per operator).
fn nary_operands(a: Arg, depth: usize) -> Arg {
    let mut out: Arg = Vec::with_capacity(a.len());
    let mut it = a.into_iter().peekable();
    while let Some(n) = it.next() {
        match n {
            MNode::Nary { chr, lim_loc, grow, sub_hide, sup_hide, sub, sup, e } if e.is_empty() && depth < WRAP_DEPTH => {
                let mut body = Vec::new();
                while let Some(next) = it.peek() {
                    let stop = match next {
                        MNode::Run(r) => r.text.chars().next().is_some_and(|c| {
                            matches!(math_class(c), crate::math::MClass::Rel | crate::math::MClass::Bin | crate::math::MClass::Punct)
                                || (matches!(c, '&' | '#') && !r.lit && !r.nor)
                        }),
                        _ => false,
                    };
                    if stop {
                        break;
                    }
                    if let Some(x) = it.next() {
                        body.push(x);
                    }
                }
                let body = merge_runs(nary_operands(body, depth + 1));
                if any_too_deep(&body) {
                    // No room to wrap the operand: it follows the operator.
                    out.push(MNode::Nary { chr, lim_loc, grow, sub_hide, sup_hide, sub, sup, e });
                    out.extend(body);
                } else {
                    out.push(MNode::Nary { chr, lim_loc, grow, sub_hide, sup_hide, sub, sup, e: body });
                }
            }
            other => out.push(other),
        }
    }
    out
}

/// What an unknown command loses, for [`parse_latex_checked`]: sizes, script styles and links
/// have no place in the tree, the rest is unknown.
fn unknown_command(name: &str) -> String {
    let kind = match name {
        "tiny" | "scriptsize" | "footnotesize" | "small" | "normalsize" | "large" | "Large" | "LARGE" | "huge" | "Huge" => "text size command",
        "scriptstyle" | "scriptscriptstyle" => "script style command",
        "href" | "url" => "link",
        _ => "command",
    };
    format!("The {kind} \\{name}")
}

/// Colour every run inside that has no colour of its own, so an inner colour wins. The tree
/// keeps a colour on runs only, so the sign of a radical inside stays uncoloured; that is a
/// loss for [`parse_latex_checked`], recorded in `lost` unless an earlier one is there.
fn paint_if_set(a: Arg, color: Option<Rgb>, lost: &RefCell<Option<String>>) -> Arg {
    match color {
        Some(color) => paint(a, color, lost),
        None => a,
    }
}

fn paint(a: Arg, color: Rgb, lost: &RefCell<Option<String>>) -> Arg {
    a.into_iter()
        .map(|n| match n {
            MNode::Run(mut r) => {
                r.color.get_or_insert(color);
                MNode::Run(r)
            }
            other => {
                if matches!(other, MNode::Rad { .. }) {
                    lost.borrow_mut().get_or_insert_with(|| "The colour of a radical sign".into());
                }
                map_args(other, &|a| paint(a, color, lost))
            }
        })
        .collect()
}

/// The base colours of the xcolor package (its manual, "Predefined colors"), by name.
const COLOR_NAMES: &[(&str, Rgb)] = &[
    ("black", Rgb(0, 0, 0)),
    ("blue", Rgb(0, 0, 255)),
    ("brown", Rgb(191, 128, 64)),
    ("cyan", Rgb(0, 255, 255)),
    ("darkgray", Rgb(64, 64, 64)),
    ("gray", Rgb(128, 128, 128)),
    ("green", Rgb(0, 255, 0)),
    ("lightgray", Rgb(191, 191, 191)),
    ("lime", Rgb(191, 255, 0)),
    ("magenta", Rgb(255, 0, 255)),
    ("olive", Rgb(128, 128, 0)),
    ("orange", Rgb(255, 128, 0)),
    ("pink", Rgb(255, 191, 191)),
    ("purple", Rgb(191, 0, 64)),
    ("red", Rgb(255, 0, 0)),
    ("teal", Rgb(0, 128, 128)),
    ("violet", Rgb(128, 0, 128)),
    ("white", Rgb(255, 255, 255)),
    ("yellow", Rgb(255, 255, 0)),
];

/// A colour spec: a base colour name, `#rgb` or `#rrggbb` (as KaTeX and MathLive take it), or
/// `RRGGBB` in the `HTML` model. A run is opaque, so `transparent` and hex with alpha are lost,
/// as are other names and models.
fn latex_color(model: Option<&str>, spec: &str) -> Result<Rgb, String> {
    let hex = match model {
        Some("HTML") => Some(spec),
        Some(_) => None,
        None => spec.strip_prefix('#'),
    };
    if let Some(hex) = hex.filter(|h| h.bytes().all(|b| b.is_ascii_hexdigit())) {
        match hex.len() {
            3 if model.is_none() => {
                return Rgb::parse(&hex.chars().flat_map(|c| [c, c]).collect::<String>()).ok_or_else(|| format!("The colour {spec}"));
            }
            6 => return Rgb::parse(hex).ok_or_else(|| format!("The colour {spec}")),
            4 | 8 if model.is_none() => return Err(format!("The translucent colour {spec}")),
            _ => {}
        }
    }
    if model.is_none() && spec == "transparent" {
        return Err(format!("The translucent colour {spec}"));
    }
    match COLOR_NAMES.iter().find(|(name, _)| *name == spec) {
        Some((_, c)) if model.is_none() => Ok(*c),
        _ => Err(format!("The colour {spec}")),
    }
}

/// Set a style on every run inside.
fn restyle(a: Arg, sty: Option<MSty>, scr: MScr, nor: bool) -> Arg {
    a.into_iter()
        .map(|n| match n {
            MNode::Run(mut r) => {
                if sty.is_some() {
                    r.sty = sty;
                }
                if scr != MScr::Roman {
                    r.scr = scr;
                }
                r.nor |= nor;
                MNode::Run(r)
            }
            other => map_args(other, &|a| restyle(a, sty, scr, nor)),
        })
        .collect()
}

// ---------------------------------------------------------------------------------------------
// Out.

/// The equation as LaTeX.
pub fn to_latex(nodes: &[MNode]) -> String {
    let mut s = String::new();
    if let [MNode::EqArr { rows }] = nodes {
        top_equation_array_node(rows, &mut s, 1);
    } else {
        arg(nodes, &mut s, 0);
    }
    s.trim().to_string()
}

fn arg(a: &[MNode], s: &mut String, depth: usize) {
    if depth > MAX_DEPTH {
        return;
    }
    for n in a {
        node(n, s, depth + 1);
    }
}

fn braced(a: &[MNode], s: &mut String, depth: usize) {
    s.push('{');
    arg(a, s, depth);
    s.push('}');
}

fn chars(text: &str, s: &mut String) {
    for c in text.chars() {
        match c {
            '{' | '}' | '%' | '$' | '#' | '&' | '_' => {
                s.push('\\');
                s.push(c);
            }
            '\\' => s.push_str("\\backslash "),
            '−' => s.push('-'),
            // LaTeX's nonbreaking space has no delimiter that trim() can remove.
            '\u{A0}' => s.push('~'),
            c if c.is_ascii() => s.push(c),
            c => match name_of(c) {
                Some(n) if !matches!(n, "sqrt" | "matrix" | "of" | "above" | "below" | "box" | "rect") => {
                    s.push('\\');
                    s.push_str(n);
                    s.push(' ');
                }
                _ => s.push(c),
            },
        }
    }
}

/// Text inside `\text{…}`: only what LaTeX would read as markup is escaped.
fn text_chars(text: &str, s: &mut String) {
    for c in text.chars() {
        match c {
            '{' | '}' | '%' | '$' | '#' | '&' | '_' | '~' => {
                s.push('\\');
                s.push(c);
            }
            // `{}` ends the command name without adding a space (spaces count in text).
            '\\' => s.push_str("\\backslash{}"),
            c => s.push(c),
        }
    }
}

/// The delimiter of a `\genfrac` argument: one character, or none for `{}` and anything else.
fn delim_arg(a: &[MNode]) -> Option<char> {
    let [MNode::Run(r)] = a else { return None };
    let mut cs = r.text.chars();
    match (cs.next(), cs.next()) {
        (Some(c), None) if c != '.' => Some(c),
        _ => None,
    }
}

/// Whether a `\genfrac` thickness is a zero length such as `0pt`, `0.0pt` or `0 em`. An empty
/// thickness means the default rule and anything that is not a plain number and unit is not zero.
fn is_zero_length(a: &[MNode]) -> bool {
    let mut text = String::new();
    for n in a {
        let MNode::Run(r) = n else { return false };
        text.extend(r.text.chars().filter(|c| !c.is_whitespace() && !matches!(c, '\u{2009}' | '\u{205F}' | '\u{2005}')));
    }
    let number = text.trim_end_matches(|c: char| c.is_ascii_alphabetic());
    let unit = &text[number.len()..];
    !number.is_empty()
        && matches!(unit, "pt" | "em" | "ex" | "mm" | "cm" | "in" | "bp" | "pc" | "sp" | "mu")
        && number.parse::<f64>().is_ok_and(|v| v == 0.0)
}

fn delim_tex(c: Option<char>) -> String {
    match c {
        None => ".".into(),
        Some('{') => "\\{".into(),
        Some('}') => "\\}".into(),
        Some('‖') => "\\|".into(),
        Some(c) if c.is_ascii() => c.to_string(),
        Some(c) => name_of(c).map(|n| format!("\\{n} ")).unwrap_or_else(|| c.to_string()),
    }
}

fn group_chr_tex(chr: char, top: bool) -> &'static str {
    match chr {
        '⏜' => "\\overparen",
        '⏝' => "\\underparen",
        '⎴' => "\\overbracket",
        '⎵' => "\\underbracket",
        _ if top => "\\overbrace",
        _ => "\\underbrace",
    }
}

fn node(node: &MNode, output: &mut String, depth: usize) {
    match node {
        MNode::Run(run) => run_node(run, output),
        MNode::Frac { kind, num, den } => fraction_node(*kind, num, den, output, depth),
        MNode::Script { kind, base, sub, sup } => script_node(*kind, base, sub, sup, output, depth),
        MNode::Rad { deg, deg_hide, e } => radical_node(deg, *deg_hide, e, output, depth),
        MNode::Nary { .. } => nary_node(node, output, depth),
        MNode::Delim { beg, end, sep, elems, .. } => delimiter_node(*beg, *end, *sep, elems, output, depth),
        MNode::Func { name, e } => {
            arg(name, output, depth);
            braced(e, output, depth);
        }
        MNode::Lim { upper, e, lim } => limit_node(*upper, e, lim, output, depth),
        MNode::Acc { chr, e } => accent_node(*chr, e, output, depth),
        MNode::Bar { top, e } => {
            output.push_str(if *top { "\\overline" } else { "\\underline" });
            braced(e, output, depth);
        }
        MNode::BorderBox { e, .. } => {
            output.push_str("\\boxed");
            braced(e, output, depth);
        }
        MNode::Boxed { e } => braced(e, output, depth),
        MNode::GroupChr { chr, top, e } => {
            output.push_str(group_chr_tex(*chr, *top));
            braced(e, output, depth);
        }
        MNode::EqArr { rows } => equation_array_node(rows, output, depth),
        MNode::Matrix { rows, .. } => matrix_node(rows, output, depth),
        MNode::Phant { e, .. } => {
            output.push_str("\\phantom");
            braced(e, output, depth);
        }
    }
}

fn run_node(run: &MRun, output: &mut String) {
    let (open, close) = if run.nor {
        ("\\text{", "}")
    } else {
        match (run.sty, run.scr) {
            (_, MScr::DoubleStruck) => ("\\mathbb{", "}"),
            (_, MScr::Script) => ("\\mathcal{", "}"),
            (_, MScr::Fraktur) => ("\\mathfrak{", "}"),
            (_, MScr::SansSerif) => ("\\mathsf{", "}"),
            (_, MScr::Monospace) => ("\\mathtt{", "}"),
            (Some(MSty::Bold), _) => ("\\mathbf{", "}"),
            (Some(MSty::BoldItalic), _) => ("\\boldsymbol{", "}"),
            (Some(MSty::Plain), _) if run.text.chars().any(char::is_alphabetic) => {
                if FUNCTION_NAMES.contains(&run.text.as_str()) {
                    output.push('\\');
                    output.push_str(&run.text);
                    output.push(' ');
                    return;
                }
                ("\\mathrm{", "}")
            }
            _ => ("", ""),
        }
    };
    output.push_str(open);
    if run.nor {
        text_chars(&run.text, output)
    } else {
        chars(&run.text, output)
    }
    output.push_str(close);
}

fn fraction_node(kind: FracKind, numerator: &[MNode], denominator: &[MNode], output: &mut String, depth: usize) {
    match kind {
        FracKind::NoBar => {
            output.push_str("\\genfrac{}{}{0pt}{}");
            braced(numerator, output, depth);
            braced(denominator, output, depth);
        }
        FracKind::Linear | FracKind::Skewed => {
            braced(numerator, output, depth);
            output.push('/');
            braced(denominator, output, depth);
        }
        FracKind::Bar => {
            output.push_str("\\frac");
            braced(numerator, output, depth);
            braced(denominator, output, depth);
        }
    }
}

fn script_node(kind: ScriptKind, base: &[MNode], sub: &[MNode], sup: &[MNode], output: &mut String, depth: usize) {
    if kind == ScriptKind::Pre {
        output.push_str("{}_");
        braced(sub, output, depth);
        output.push('^');
        braced(sup, output, depth);
        braced(base, output, depth);
        return;
    }
    // An operator name takes its scripts directly (`\sin^{2}`): in braces it would no longer apply
    // to what follows it when read back.
    match base {
        [MNode::Run(r)] if is_function_name(r) => run_node(r, output),
        _ => braced(base, output, depth),
    }
    if matches!(kind, ScriptKind::Sub | ScriptKind::SubSup) {
        output.push('_');
        braced(sub, output, depth);
    }
    if matches!(kind, ScriptKind::Sup | ScriptKind::SubSup) {
        output.push('^');
        braced(sup, output, depth);
    }
}

/// Is `r` an operator name the writer writes as a command (`\sin`, `\log`)?
fn is_function_name(r: &MRun) -> bool {
    !r.nor && r.sty == Some(MSty::Plain) && r.scr == MScr::Roman && FUNCTION_NAMES.contains(&r.text.as_str())
}

fn radical_node(degree: &[MNode], degree_hidden: bool, expression: &[MNode], output: &mut String, depth: usize) {
    output.push_str("\\sqrt");
    if !degree_hidden && !degree.is_empty() {
        output.push('[');
        arg(degree, output, depth);
        output.push(']');
    }
    braced(expression, output, depth);
}

fn nary_node(node: &MNode, output: &mut String, depth: usize) {
    let MNode::Nary { chr, lim_loc, sub_hide, sup_hide, sub, sup, e, .. } = node else { return };
    match name_of(*chr) {
        Some(name) => {
            output.push('\\');
            output.push_str(name);
        }
        None => output.push(*chr),
    }
    match lim_loc {
        Some(crate::math::LimLoc::UndOvr) => output.push_str("\\limits"),
        Some(crate::math::LimLoc::SubSup) if !crate::math::is_integral(*chr) => output.push_str("\\nolimits"),
        _ => {}
    }
    if !sub_hide && !sub.is_empty() {
        output.push('_');
        braced(sub, output, depth);
    }
    if !sup_hide && !sup.is_empty() {
        output.push('^');
        braced(sup, output, depth);
    }
    output.push(' ');
    braced(e, output, depth);
}

fn delimiter_node(begin: Option<char>, end: Option<char>, separator: Option<char>, elements: &[Arg], output: &mut String, depth: usize) {
    output.push_str("\\left");
    output.push_str(&delim_tex(begin));
    let middle = separator.map(|c| format!("\\middle{}", delim_tex(Some(c)))).unwrap_or_else(|| "\\middle|".to_string());
    for (index, element) in elements.iter().enumerate() {
        if index > 0 {
            output.push_str(&middle);
        }
        arg(element, output, depth);
    }
    output.push_str("\\right");
    output.push_str(&delim_tex(end));
}

fn limit_node(upper: bool, expression: &[MNode], limit: &[MNode], output: &mut String, depth: usize) {
    let simple = matches!(expression, [MNode::Run(run)] if run.sty == Some(MSty::Plain) && FUNCTION_NAMES.contains(&run.text.as_str()));
    if simple && !upper {
        arg(expression, output, depth);
        output.push('_');
        braced(limit, output, depth);
    } else if let [MNode::GroupChr { chr, top, e: inner }] = expression {
        output.push_str(group_chr_tex(*chr, *top));
        braced(inner, output, depth);
        output.push(if upper { '^' } else { '_' });
        braced(limit, output, depth);
    } else {
        output.push_str(if upper { "\\overset" } else { "\\underset" });
        braced(limit, output, depth);
        braced(expression, output, depth);
    }
}

fn accent_node(character: char, expression: &[MNode], output: &mut String, depth: usize) {
    let command = match character {
        '\u{302}' => "hat",
        '\u{303}' => "tilde",
        '\u{307}' => "dot",
        '\u{308}' => "ddot",
        '\u{20DB}' => "dddot",
        '\u{30C}' => "check",
        '\u{306}' => "breve",
        '\u{301}' => "acute",
        '\u{300}' => "grave",
        '\u{305}' | '\u{AF}' => "bar",
        '\u{20D6}' => "overleftarrow",
        '\u{20E1}' => "overleftrightarrow",
        _ => "vec",
    };
    output.push('\\');
    output.push_str(command);
    braced(expression, output, depth);
}

fn plain_tag_run(run: &MRun) -> bool {
    !run.nor
        && !run.lit
        && run.sty.is_none()
        && run.scr == MScr::Roman
        && run.size.is_none()
        && run.color.is_none()
        && run.font.is_none()
        && run.brk.is_none()
        && !run.text.contains('\n')
}

/// Split a row at its top-level equation-number `#` when the trailing number is plain text that
/// `\tag{…}` or `\tag*{…}` can represent.
fn split_tag_row(row: &[MNode]) -> Option<(Arg, String)> {
    let mut eq = Vec::new();
    for (i, n) in row.iter().enumerate() {
        if let MNode::Run(r) = n
            && !r.lit
            && !r.nor
            && let Some(b) = r.text.find('#')
        {
            if b > 0 {
                let mut left = r.clone();
                left.text.truncate(b);
                eq.push(MNode::Run(left));
            }
            let mut tail = String::new();
            let rest = r.text.get(b + 1..).unwrap_or("");
            if !rest.is_empty() {
                let mut right = r.clone();
                right.text = rest.to_string();
                if !plain_tag_run(&right) {
                    return None;
                }
                tail.push_str(rest);
            }
            for after in row.get(i + 1..).unwrap_or(&[]) {
                let MNode::Run(t) = after else { return None };
                if !plain_tag_run(t) {
                    return None;
                }
                tail.push_str(&t.text);
            }
            return Some((eq, tail));
        }
        eq.push(n.clone());
    }
    None
}

fn emit_tag(tail: &str, output: &mut String) {
    if let Some(inner) = tail.strip_prefix(" (").and_then(|s| s.strip_suffix(')')) {
        output.push_str("\\tag{");
        text_chars(inner, output);
        output.push('}');
    } else {
        output.push_str("\\tag*{");
        text_chars(tail, output);
        output.push('}');
    }
}

fn emit_aligned_nodes(row: &[MNode], output: &mut String, depth: usize) {
    for child_node in row {
        match child_node {
            MNode::Run(run) if !run.lit && !run.nor && run.text.contains('&') => {
                for (index, part) in run.text.split('&').enumerate() {
                    if index > 0 {
                        output.push('&');
                    }
                    let mut piece = run.clone();
                    piece.text = part.to_string();
                    run_node(&piece, output);
                }
            }
            other => node(other, output, depth + 1),
        }
    }
}

fn top_equation_array_node(rows: &[Arg], output: &mut String, depth: usize) {
    if let [row] = rows
        && !row.iter().any(|n| matches!(n, MNode::Run(r) if !r.lit && !r.nor && r.text.contains('&')))
        && let Some((eq, tail)) = split_tag_row(row)
    {
        arg(&eq, output, depth);
        emit_tag(&tail, output);
        return;
    }
    let split: Vec<Option<(Arg, String)>> = rows.iter().map(|row| split_tag_row(row)).collect();
    if split.iter().all(Option::is_none) {
        equation_array_node(rows, output, depth);
        return;
    }
    output.push_str("\\begin{align*}");
    for (index, (row, tagged)) in rows.iter().zip(split.iter()).enumerate() {
        if index > 0 {
            output.push_str("\\\\");
        }
        if let Some((eq, tail)) = tagged {
            emit_aligned_nodes(eq, output, depth);
            emit_tag(tail, output);
        } else {
            emit_aligned_nodes(row, output, depth);
        }
    }
    output.push_str("\\end{align*}");
}

fn equation_array_node(rows: &[Arg], output: &mut String, depth: usize) {
    if rows.len() == 1
        && let Some(row) = rows.first()
        && crate::math::has_number_mark(row)
    {
        arg(row, output, depth);
        return;
    }
    output.push_str("\\begin{aligned}");
    for (index, row) in rows.iter().enumerate() {
        if index > 0 {
            output.push_str("\\\\");
        }
        emit_aligned_nodes(row, output, depth);
    }
    output.push_str("\\end{aligned}");
}

fn matrix_node(rows: &[Vec<Arg>], output: &mut String, depth: usize) {
    output.push_str("\\begin{matrix}");
    for (row_index, row) in rows.iter().enumerate() {
        if row_index > 0 {
            output.push_str("\\\\");
        }
        for (column, cell) in row.iter().enumerate() {
            if column > 0 {
                output.push('&');
            }
            arg(cell, output, depth);
        }
    }
    output.push_str("\\end{matrix}");
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::math::{LimLoc, MathJc};

    #[test]
    fn latex_structures() {
        let n = parse_latex(r"x=\frac{-b\pm\sqrt{b^2-4ac}}{2a}");
        assert_eq!(crate::math::to_linear(&n), "x=(-b±√(b^2-4ac))/2a");
        let n = parse_latex(r"\sum_{i=1}^{n} i^2 = \frac{n(n+1)(2n+1)}{6}");
        let MNode::Nary { chr, sub, sup, e, .. } = &n[0] else { panic!("{n:#?}") };
        assert_eq!((*chr, sub.len(), sup.len()), ('∑', 1, 1));
        assert!(matches!(e.first(), Some(MNode::Script { .. })), "{e:#?}");
        let n = parse_latex(r"\begin{pmatrix} a & b \\ c & d \end{pmatrix}");
        assert!(
            matches!(&n[0], MNode::Delim { beg: Some('('), elems, .. } if matches!(elems[0][0], MNode::Matrix { ref rows, .. } if rows.len() == 2))
        );
        let n = parse_latex(r"f(x)=\begin{cases} x & x\ge 0\\ -x & x<0\end{cases}");
        assert!(n.iter().any(|m| matches!(m, MNode::Delim { beg: Some('{'), end: None, .. })), "{n:#?}");
        let n = parse_latex(r"\lim_{n\to\infty}\left(1+\frac{1}{n}\right)^n");
        assert!(matches!(&n[0], MNode::Func { .. }), "{n:#?}");
        let n = parse_latex(r"\mathbb{R}\hat{x}\text{ if }\overbrace{a+b}^{k}");
        assert!(matches!(&n[0], MNode::Run(r) if r.scr == MScr::DoubleStruck));
        let _ = (LimLoc::UndOvr, MathJc::Center);
    }

    #[test]
    fn latex_binom_round_trip() {
        let a = parse_latex(r"\binom{n}{k}");
        let l = to_latex(&a);
        assert_eq!(parse_latex(&l), a, "exported as {l}");
        let nobar = |n: &str, k: &str| MNode::Frac { kind: FracKind::NoBar, num: parse_latex(n), den: parse_latex(k) };
        let b = parse_latex(r"\genfrac{}{}{0pt}{}{n}{k}");
        assert_eq!(b, vec![nobar("n", "k")]);
        assert_eq!(parse_latex(&to_latex(&b)), b);
        // Other spellings of a zero thickness.
        for z in ["0 pt", "0.0pt", r"0\,pt", "0em"] {
            let c = parse_latex(&format!(r"\genfrac{{}}{{}}{{{z}}}{{}}{{n}}{{k}}"));
            assert_eq!(c, vec![nobar("n", "k")], "thickness {z}");
        }
        // A non-zero or default thickness keeps the bar.
        for t in ["1pt", "0.4pt", ""] {
            let c = parse_latex(&format!(r"\genfrac{{}}{{}}{{{t}}}{{}}{{n}}{{k}}"));
            let bar = MNode::Frac { kind: FracKind::Bar, num: parse_latex("n"), den: parse_latex("k") };
            assert_eq!(c, vec![bar], "thickness {t:?}");
        }
        // Delimiters are kept.
        let d = parse_latex(r"\genfrac(){0pt}{}{n}{k}");
        assert_eq!(d, a);
        let e = parse_latex(r"\genfrac[]{0pt}{}{n}{k}");
        assert!(matches!(&e[..], [MNode::Delim { beg: Some('['), end: Some(']'), .. }]), "{e:#?}");
        assert_eq!(parse_latex(&to_latex(&e)), e);
    }

    #[test]
    fn latex_round_trip() {
        for lin in ["x=(-b±√(b^2-4ac))/2a", "∑_(i=1)^n▒i^2", "√(3&x)", "a⃗+x̂", "■(a&b@c&d)", "sin⁡x+cos⁡y", "e^(-x^2)"] {
            let n = crate::math::parse_linear(lin);
            let tex = to_latex(&n);
            let back = parse_latex(&tex);
            assert_eq!(crate::math::to_linear(&back), crate::math::to_linear(&n), "{lin} → {tex}");
        }
    }

    #[test]
    fn group_character_latex_roundtrip() {
        for cmd in ["\\overparen{a+b}", "\\underparen{a+b}", "\\overbracket{x}", "\\underbracket{x}"] {
            let n = parse_latex(cmd);
            let tex = to_latex(&n);
            assert_eq!(tex, cmd);
        }
    }

    #[test]
    fn hostile_latex_never_panics() {
        for s in ["", "\\", "{", "}", "^", "_", "\\frac", "\\sqrt[", "\\left(", "\\right)", "\\begin{matrix", "&&\\\\", "{{{{", "\\end{x}", "a^^b__c"]
        {
            let _ = to_latex(&parse_latex(s));
        }
        let deep = "{".repeat(5000);
        let _ = parse_latex(&deep);
        let deep = "\\frac{".repeat(3000);
        let _ = parse_latex(&deep);
        let deep = "\\sqrt".repeat(5000);
        let _ = parse_latex(&deep);
        let deep = "\\hat".repeat(5000) + "x";
        let _ = parse_latex(&deep);
    }

    #[test]
    fn array_column_specs_and_aligned_optional_args() {
        let n = parse_latex(r"\begin{array}{lcr} a & b & c \\ d & e & f \end{array}");
        let MNode::Matrix { rows, col_jc } = &n[0] else { panic!("{n:#?}") };
        assert_eq!(col_jc, &[ColJc::Left, ColJc::Center, ColJc::Right]);
        assert_eq!(rows.len(), 2);
        assert_eq!(crate::math::to_linear(&rows[0][0]), "a");
        assert_eq!(crate::math::to_linear(&rows[0][1]), "b");
        assert_eq!(crate::math::to_linear(&rows[0][2]), "c");

        let n = parse_latex(r"\begin{aligned}[t] x &= 1 \\ y &= 2 \end{aligned}");
        assert!(matches!(&n[0], MNode::EqArr { rows } if rows.len() == 2));
    }

    #[test]
    fn operatorname_starred_and_tag() {
        let n = parse_latex(r"\operatorname*{argmin}_{x} f(x)");
        assert!(matches!(&n[0], MNode::Lim { upper: false, .. }));

        let n = parse_latex(r"E=mc^2 \tag{1}");
        let MNode::EqArr { rows } = &n[0] else { panic!("{n:#?}") };
        assert!(crate::math::has_number_mark(&rows[0]));

        let n = parse_latex(r"E=mc^2 \tag*{(A)}");
        let MNode::EqArr { rows } = &n[0] else { panic!("{n:#?}") };
        assert!(crate::math::has_number_mark(&rows[0]));
    }

    #[test]
    fn equation_number_tag_and_literal_hash_round_trip() {
        // Single-line numbered equations with \tag and \tag* round-trip cleanly and keep linear form.
        for (input, expected_tex, expected_lin) in [
            (r"E=mc^2 \tag{1}", r"E=m{c}^{2}\tag{1}", "E=mc^2# (1)"),
            (r"E=mc^2 \tag*{A}", r"E=m{c}^{2}\tag*{A}", "E=mc^2#A"),
            (r"E=mc^2 \tag*{(A)}", r"E=m{c}^{2}\tag*{(A)}", "E=mc^2#(A)"),
            (r"a+b=c \tag{2.3a}", r"a+b=c\tag{2.3a}", "a+b=c# (2.3a)"),
            (r"E=mc^2 \tag{Eq. 1}", r"E=m{c}^{2}\tag{Eq. 1}", "E=mc^2# (Eq. 1)"),
            (r"E=mc^2 \tag*{App. A}", r"E=m{c}^{2}\tag*{App. A}", "E=mc^2#App. A"),
        ] {
            let nodes = parse_latex(input);
            assert_eq!(parse_latex_checked(input), Ok(nodes.clone()), "{input} checked");
            let [MNode::EqArr { rows }] = &nodes[..] else { panic!("{input} -> {nodes:#?}") };
            assert_eq!(rows.len(), 1);
            assert!(crate::math::has_number_mark(&rows[0]), "{input} -> {nodes:#?}");
            let tex = to_latex(&nodes);
            assert_eq!(tex, expected_tex, "{input}");
            assert_eq!(parse_latex_checked(&tex), Ok(nodes.clone()), "{input} checked round-trip via {tex}");
            assert_eq!(crate::math::to_linear(&nodes), expected_lin, "{input} linear");
        }

        // Multi-line aligned/align environments with numbers use `align*` (valid in amsmath/MathJax/KaTeX);
        // unnumbered arrays stay `aligned`.
        for (input, expected_tex, row_marks) in [
            (r"\begin{aligned} a &= 1 \tag{1} \\ b &= 2 \end{aligned}", r"\begin{align*}a&=1\tag{1}\\b&=2\end{align*}", [true, false]),
            (r"\begin{align} a &= 1 \tag{1} \\ b &= 2 \tag*{A} \end{align}", r"\begin{align*}a&=1\tag{1}\\b&=2\tag*{A}\end{align*}", [true, true]),
            (r"\begin{aligned} a &= 1 \\ b &= 2 \end{aligned}", r"\begin{aligned}a&=1\\b&=2\end{aligned}", [false, false]),
        ] {
            let nodes = parse_latex(input);
            assert_eq!(parse_latex_checked(input), Ok(nodes.clone()), "{input} checked");
            let [MNode::EqArr { rows }] = &nodes[..] else { panic!("{input} -> {nodes:#?}") };
            assert_eq!(rows.len(), 2);
            assert_eq!([crate::math::has_number_mark(&rows[0]), crate::math::has_number_mark(&rows[1])], row_marks, "{input}");
            let tex = to_latex(&nodes);
            assert_eq!(tex, expected_tex, "{input}");
            assert_eq!(parse_latex_checked(&tex), Ok(nodes), "{input} checked round-trip via {tex}");
        }

        let single_aligned_tagged = parse_latex_checked(r"\begin{aligned} a &= 1 \tag{1} \end{aligned}").expect("checked single aligned");
        assert_eq!(to_latex(&single_aligned_tagged), r"\begin{align*}a&=1\tag{1}\end{align*}");
        assert_eq!(parse_latex_checked(&to_latex(&single_aligned_tagged)), Ok(single_aligned_tagged));

        // Nested or sibling EqArr with a number mark must keep `main` output (no `\tag` or `align*`).
        let numbered_single = MNode::EqArr { rows: vec![vec![MNode::Run(MRun::new("x=1# (1)"))]] };
        let numbered_multi = MNode::EqArr { rows: vec![vec![MNode::Run(MRun::new("a&=1# (1)"))], vec![MNode::Run(MRun::new("b&=2"))]] };
        for (label, nodes, expected) in [
            (
                "in frac",
                vec![MNode::Frac { kind: FracKind::Bar, num: vec![numbered_multi.clone()], den: vec![MNode::Run(MRun::new("2"))] }],
                r"\frac{\begin{aligned}a&=1\# (1)\\b&=2\end{aligned}}{2}",
            ),
            (
                "in delim",
                vec![MNode::Delim {
                    beg: Some('('),
                    end: Some(')'),
                    sep: None,
                    grow: true,
                    shp_match: false,
                    elems: vec![vec![numbered_multi.clone()]],
                }],
                r"\left(\begin{aligned}a&=1\# (1)\\b&=2\end{aligned}\right)",
            ),
            (
                "in matrix",
                vec![MNode::Matrix { rows: vec![vec![vec![numbered_single.clone()]]], col_jc: Vec::new() }],
                r"\begin{matrix}x=1\# (1)\end{matrix}",
            ),
            ("sibling single", vec![MNode::Run(MRun::new("x+")), numbered_single], r"x+x=1\# (1)"),
            ("sibling multi", vec![MNode::Run(MRun::new("x+")), numbered_multi], r"x+\begin{aligned}a&=1\# (1)\\b&=2\end{aligned}"),
        ] {
            assert_eq!(to_latex(&nodes), expected, "{label}");
        }

        // Literal `\#` alone, in an expression, and inside `\text{...}` is not wrapped in EqArr.
        for (input, expected_tex, expected_lin) in
            [(r"\#", r"\#", "#"), (r"n = \# S", r"n=\#S", "n=#S"), (r"\text{item \#1}", r"\text{item \#1}", "item #1")]
        {
            let nodes = parse_latex_checked(input).expect("checked literal hash");
            assert!(!matches!(nodes.as_slice(), [MNode::EqArr { .. }]), "{input} must not wrap in EqArr: {nodes:#?}");
            assert!(!crate::math::has_number_mark(&nodes), "{input} must not have number mark: {nodes:#?}");
            let tex = to_latex(&nodes);
            assert_eq!(tex, expected_tex, "{input}");
            assert_eq!(parse_latex_checked(&tex), Ok(nodes.clone()), "{input} round-trip via {tex}");
            assert_eq!(crate::math::to_linear(&nodes), expected_lin, "{input} linear");
        }

        // An equation with both a literal `\#` and a `\tag{1}` keeps both across round-trip.
        let both = parse_latex_checked(r"n = \# S \tag{1}").expect("checked literal hash + tag");
        let [MNode::EqArr { rows }] = &both[..] else { panic!("{both:#?}") };
        assert!(crate::math::has_number_mark(&rows[0]), "{both:#?}");
        assert!(rows[0].iter().any(|n| matches!(n, MNode::Run(r) if r.lit && r.text == "#")), "{both:#?}");
        let both_tex = to_latex(&both);
        assert_eq!(both_tex, r"n=\#S\tag{1}");
        assert_eq!(parse_latex_checked(&both_tex), Ok(both.clone()), "round-trip via {both_tex}");
        assert_eq!(crate::math::to_linear(&both), "n=#S# (1)");

        // Structured number parts that cannot be written as plain `\tag` fall back to `main` output.
        let structured = vec![MNode::EqArr {
            rows: vec![vec![
                MNode::Run(MRun::new("x=1#")),
                MNode::Frac { kind: FracKind::Bar, num: vec![MNode::Run(MRun::new("1"))], den: vec![MNode::Run(MRun::new("2"))] },
            ]],
        }];
        assert_eq!(to_latex(&structured), r"x=1\#\frac{1}{2}");

        let structured_amp = vec![MNode::EqArr {
            rows: vec![vec![
                MNode::Run(MRun::new("a&=1#")),
                MNode::Frac { kind: FracKind::Bar, num: vec![MNode::Run(MRun::new("1"))], den: vec![MNode::Run(MRun::new("2"))] },
            ]],
        }];
        assert_eq!(to_latex(&structured_amp), r"a\&=1\#\frac{1}{2}");

        // craft-libs features: `%` comments around `\tag`, colour before `\tag`, and length cap reporting.
        let comment_tag = parse_latex_checked("E=mc^2 % comment\n\\tag % comment\n{Eq. 1}").expect("checked comment tag");
        assert_eq!(to_latex(&comment_tag), r"E=m{c}^{2}\tag{Eq. 1}");

        let colored_eq = parse_latex_checked(r"\textcolor{red}{E}=mc^2 \tag{1}").expect("checked colored tag");
        let [MNode::EqArr { rows }] = &colored_eq[..] else { panic!("{colored_eq:#?}") };
        assert!(matches!(&rows[0][0], MNode::Run(r) if r.text == "E" && r.color.is_some()), "{rows:#?}");
        assert!(crate::math::has_number_mark(&rows[0]), "{rows:#?}");
        assert_eq!(to_latex(&colored_eq), r"E=m{c}^{2}\tag{1}");

        // A `\color` declaration that also colours the `# (1)` run falls back to `main` output.
        let colored_tag = parse_latex_checked(r"\color{red} E=mc^2 \tag{1}").expect("checked colored decl tag");
        assert_eq!(to_latex(&colored_tag), r"E=m{c}^{2}\# (1)");

        let too_long = format!("{}\\tag{{1}}", "x".repeat(MAX_INPUT_CHARS + 5));
        assert!(parse_latex_checked(&too_long).is_err());
    }

    #[test]
    fn nary_at_end_keeps_equation_number_tag() {
        // \sum, \int and \prod before \tag / \tag* must not pull the number mark into their operand.
        for (input, expected_tex) in [
            (r"E=\sum_i x_i\tag{1}", r"E=\sum_{i} {{x}_{i}}\tag{1}"),
            (r"E=\sum_i x \tag{1}", r"E=\sum_{i} {x}\tag{1}"),
            (r"E=\sum_{i=1}^{n} x_i \tag*{A}", r"E=\sum_{i=1}^{n} {{x}_{i}}\tag*{A}"),
            (r"I=\int_0^1 f(x) dx \tag{2}", r"I=\int_{0}^{1} {f(x)dx}\tag{2}"),
            (r"I=\int f \tag*{B}", r"I=\int {f}\tag*{B}"),
            (r"P=\prod_{k=1}^{n} a_k \tag{3}", r"P=\prod_{k=1}^{n} {{a}_{k}}\tag{3}"),
            (r"P=\prod_k a_k \tag*{C}", r"P=\prod_{k} {{a}_{k}}\tag*{C}"),
            (r"S=\sum_i \sum_j x_{ij} \tag{4}", r"S=\sum_{i} {\sum_{j} {{x}_{ij}}}\tag{4}"),
            (r"S=\sum_i \sum_j x \tag*{D}", r"S=\sum_{i} {\sum_{j} {x}}\tag*{D}"),
        ] {
            let nodes = parse_latex_checked(input).expect("checked nary tag");
            let [MNode::EqArr { rows }] = &nodes[..] else { panic!("{input} -> {nodes:#?}") };
            assert_eq!(rows.len(), 1, "{input}");
            assert!(crate::math::has_number_mark(&rows[0]), "{input} -> {nodes:#?}");
            let tex = to_latex(&nodes);
            assert_eq!(tex, expected_tex, "{input}");
            assert_eq!(parse_latex_checked(&tex), Ok(nodes), "{input} round-trip via {tex}");
        }

        // Multi-line align with n-ary operators at the end of tagged rows.
        let aligned =
            parse_latex_checked(r"\begin{align} a &= \sum_i x_i \tag{1} \\ b &= \int_0^1 f dx \tag*{A} \end{align}").expect("checked aligned");
        let [MNode::EqArr { rows }] = &aligned[..] else { panic!("{aligned:#?}") };
        assert_eq!(rows.len(), 2);
        assert!(crate::math::has_number_mark(&rows[0]), "{aligned:#?}");
        assert!(crate::math::has_number_mark(&rows[1]), "{aligned:#?}");
        let aligned_tex = to_latex(&aligned);
        assert_eq!(aligned_tex, r"\begin{align*}a&=\sum_{i} {{x}_{i}}\tag{1}\\b&=\int_{0}^{1} {fdx}\tag*{A}\end{align*}");
        assert_eq!(parse_latex_checked(&aligned_tex), Ok(aligned), "aligned round-trip via {aligned_tex}");

        // Counter-check: literal `\#` stays inside the n-ary operand and does not number the equation.
        let lit_only = parse_latex_checked(r"\sum_i \# S_i").expect("checked lit only");
        assert!(!matches!(lit_only.as_slice(), [MNode::EqArr { .. }]), "{lit_only:#?}");
        let [MNode::Nary { e, .. }] = &lit_only[..] else { panic!("{lit_only:#?}") };
        assert!(e.iter().any(|n| matches!(n, MNode::Run(r) if r.lit && r.text == "#")), "{e:#?}");
        let lit_tex = to_latex(&lit_only);
        assert_eq!(lit_tex, r"\sum_{i} {\#{S}_{i}}");
        assert_eq!(parse_latex_checked(&lit_tex), Ok(lit_only), "lit round-trip via {lit_tex}");

        // Combined literal `\#` inside the operand and `\tag{5}` outside as the equation number.
        let lit_and_tag = parse_latex_checked(r"\sum_i \# S_i \tag{5}").expect("checked lit + tag");
        let [MNode::EqArr { rows }] = &lit_and_tag[..] else { panic!("{lit_and_tag:#?}") };
        assert!(crate::math::has_number_mark(&rows[0]), "{lit_and_tag:#?}");
        let lit_and_tag_tex = to_latex(&lit_and_tag);
        assert_eq!(lit_and_tag_tex, r"\sum_{i} {\#{S}_{i}}\tag{5}");
        assert_eq!(parse_latex_checked(&lit_and_tag_tex), Ok(lit_and_tag), "lit+tag round-trip via {lit_and_tag_tex}");

        // craft-libs feature: colour on the sum operand stays on the operand while `\tag` stays outside.
        let colored_sum = parse_latex_checked(r"E=\sum_i \textcolor{red}{x_i}\tag{1}").expect("checked colored sum tag");
        let [MNode::EqArr { rows }] = &colored_sum[..] else { panic!("{colored_sum:#?}") };
        assert!(crate::math::has_number_mark(&rows[0]), "{rows:#?}");
        assert!(
            matches!(&rows[0][1], MNode::Nary { e, .. } if matches!(e.as_slice(), [MNode::Script { base, .. }] if matches!(base.as_slice(), [MNode::Run(r)] if r.color.is_some()))),
            "{rows:#?}"
        );
        assert_eq!(to_latex(&colored_sum), r"E=\sum_{i} {{x}_{i}}\tag{1}");
    }

    #[test]
    fn tag_anywhere_in_row_moves_to_row_end() {
        // `\tag` / `\tag*` at the start, middle, inside `{…}`, or before an n-ary operand moves to row end.
        for (input, expected_tex) in [
            (r"\tag{1} x=y", r"x=y\tag{1}"),
            (r"\tag*{A} x=y", r"x=y\tag*{A}"),
            (r"x \tag{1} = y", r"x=y\tag{1}"),
            (r"{\tag{1}} x=y", r"x=y\tag{1}"),
            (r"\tag{1} \sum_i x_i", r"\sum_{i} {{x}_{i}}\tag{1}"),
            (r"\sum_i \tag{1} x_i", r"\sum_{i} {{x}_{i}}\tag{1}"),
            (r"\tag{1} {a+b}", r"a+b\tag{1}"),
            (r"{a+b} \tag{1}", r"a+b\tag{1}"),
            (r"\tag{1} \text{if } x=y", r"\text{if }x=y\tag{1}"),
            (r"\tag{1} \sum_i \# S_i", r"\sum_{i} {\#{S}_{i}}\tag{1}"),
        ] {
            let nodes = parse_latex_checked(input).expect("checked deferred tag");
            let [MNode::EqArr { rows }] = &nodes[..] else { panic!("{input} -> {nodes:#?}") };
            assert_eq!(rows.len(), 1, "{input}");
            assert!(crate::math::has_number_mark(&rows[0]), "{input} -> {nodes:#?}");
            let tex = to_latex(&nodes);
            assert_eq!(tex, expected_tex, "{input}");
            assert_eq!(parse_latex_checked(&tex), Ok(nodes), "{input} round-trip via {tex}");
        }

        // Across `&` and n-ary operators inside multi-line `align`.
        for (input, expected_tex) in [
            (r"\begin{align} \tag{1} a &= b \\ c \tag*{A} &= d \end{align}", r"\begin{align*}a&=b\tag{1}\\c&=d\tag*{A}\end{align*}"),
            (
                r"\begin{align} a \tag{1} &= \sum_i x_i \\ b &= \int_0^1 \tag*{B} f dx \end{align}",
                r"\begin{align*}a&=\sum_{i} {{x}_{i}}\tag{1}\\b&=\int_{0}^{1} {fdx}\tag*{B}\end{align*}",
            ),
        ] {
            let nodes = parse_latex_checked(input).expect("checked aligned deferred tag");
            let [MNode::EqArr { rows }] = &nodes[..] else { panic!("{input} -> {nodes:#?}") };
            assert_eq!(rows.len(), 2, "{input}");
            let tex = to_latex(&nodes);
            assert_eq!(tex, expected_tex, "{input}");
            assert_eq!(parse_latex_checked(&tex), Ok(nodes), "{input} round-trip via {tex}");
        }

        // Multiple `\tag` in one row: keep both (nothing silently lost), report in `parse_latex_checked`,
        // and fall back cleanly instead of merging into one broken `\tag`.
        let multi = parse_latex(r"\tag{1} x=y \tag{2}");
        assert!(parse_latex_checked(r"\tag{1} x=y \tag{2}").is_err());
        let lin = crate::math::to_linear(&multi);
        assert!(lin.contains("(1)") && lin.contains("(2)") && lin.contains("x=y"), "{lin}");
        let multi_tex = to_latex(&multi);
        assert!(!multi_tex.contains(r"\tag{") && multi_tex.contains("(1)") && multi_tex.contains("(2)"), "{multi_tex}");

        // Counter-checks: typed linear `#` already at the end (plain `#1` -> `\tag*{1}`, parenthesised
        // `#(1)` stays a `Delim` fallback as before), and `\tag` inside a matrix cell does not leak.
        for (lin, expected_tex, expected_lin) in [
            ("E=mc^2#1", r"E=m{c}^{2}\tag*{1}", "E=mc^2#1"),
            ("E=∑_i▒x_i#1", r"E=\sum_{i} {{x}_{i}}\tag*{1}", "E=∑_i▒(x_i)#1"),
            ("E=mc^2#(1)", r"E=m{c}^{2}\#\left(1\right)", "E=mc^2#(1)"),
        ] {
            let nodes = crate::math::parse_linear(lin);
            assert_eq!(to_latex(&nodes), expected_tex, "{lin}");
            let out_lin = crate::math::to_linear(&nodes);
            assert_eq!(out_lin, expected_lin, "{lin}");
            assert_eq!(crate::math::parse_linear(&out_lin), nodes, "{lin} linear round-trip via {out_lin}");
        }
        // Bare `#` after an n-ary operator ends the operand and stays at row level; literal `\#` stays inside.
        for (input, expected_tex) in [
            ("E=mc^2 # (1)", r"E=m{c}^{2}\tag*{(1)}"),
            (r"E=\sum_i x_i # (1)", r"E=\sum_{i} {{x}_{i}}\tag*{(1)}"),
            (r"E=\sum_i x_i #\ (1)", r"E=\sum_{i} {{x}_{i}}\tag{1}"),
            (r"\sum_i \prod_j x_j # (1)", r"\sum_{i} {\prod_{j} {{x}_{j}}}\tag*{(1)}"),
        ] {
            let nodes = parse_latex_checked(input).expect("checked bare hash");
            let [MNode::EqArr { rows }] = &nodes[..] else { panic!("{input} -> {nodes:#?}") };
            assert!(crate::math::has_number_mark(&rows[0]), "{input} -> {nodes:#?}");
            let tex = to_latex(&nodes);
            assert_eq!(tex, expected_tex, "{input}");
            assert_eq!(parse_latex_checked(&tex), Ok(nodes), "{input} round-trip via {tex}");
        }

        let in_matrix = parse_latex(r"\begin{pmatrix} a \tag{1} & b \end{pmatrix}");
        assert!(matches!(in_matrix.as_slice(), [MNode::Delim { .. }]), "matrix tag must not leak to top-level EqArr: {in_matrix:#?}");
        assert!(!to_latex(&in_matrix).contains(r"\tag"));

        // `\tag` between a function name (or `\operatorname`) and its scripts/operand must not drop them.
        for (mid_tag, end_tag, round_trips) in [
            (r"\sin\tag{1} x", r"\sin x\tag{1}", true),
            (r"\sin\tag{1}^2 x", r"\sin^2 x\tag{1}", true),
            (r"\sin^2\tag*{A} x", r"\sin^2 x\tag*{A}", true),
            (r"\lim\tag{1}_{x} f", r"\lim_{x} f\tag{1}", true),
            (r"\operatorname{log}\tag{1} x", r"\operatorname{log} x\tag{1}", true),
            (r"\operatorname{sgn}\tag{1} x", r"\operatorname{sgn} x\tag{1}", false),
            (r"\operatorname*{arg}\tag{1}_{x} f", r"\operatorname*{arg}_{x} f\tag{1}", false),
        ] {
            let nodes = parse_latex_checked(mid_tag).expect("checked mid-tag func");
            let end_nodes = parse_latex_checked(end_tag).expect("checked end-tag func");
            assert_eq!(nodes, end_nodes, "{mid_tag}");
            let tex = to_latex(&nodes);
            assert_eq!(tex, to_latex(&end_nodes), "{mid_tag} latex");
            if round_trips {
                assert_eq!(parse_latex_checked(&tex), Ok(nodes.clone()), "{mid_tag} round-trip via {tex}");
            }
            assert_eq!(crate::math::to_linear(&nodes), crate::math::to_linear(&end_nodes), "{mid_tag} linear");
        }
        // Without a following operand, both the function name and the tag are preserved.
        let bare_fn = parse_latex_checked(r"\sin\tag{1}").expect("checked bare fn tag");
        let [MNode::EqArr { rows }] = &bare_fn[..] else { panic!("{bare_fn:#?}") };
        assert!(crate::math::has_number_mark(&rows[0]), "{bare_fn:#?}");
        assert!(matches!(&rows[0][0], MNode::Run(r) if r.text == "sin"), "{bare_fn:#?}");
        let bare_tex = to_latex(&bare_fn);
        assert_eq!(bare_tex, r"\sin \tag{1}");
        assert_eq!(parse_latex_checked(&bare_tex), Ok(bare_fn), "bare fn round-trip via {bare_tex}");
    }

    #[test]
    fn delim_preserves_custom_separator() {
        let delim = MNode::Delim {
            beg: Some('{'),
            end: Some('}'),
            sep: Some('‖'),
            grow: true,
            shp_match: false,
            elems: vec![vec![MNode::Run(MRun::new("x"))], vec![MNode::Run(MRun::new("y"))]],
        };
        let tex = to_latex(&[delim]);
        assert!(tex.contains(r"\middle\|"), "Expected \\middle\\|, got: {tex}");
    }

    /// Commands MathLive and typed input use, from equaSHion (storytold/craft-libs#29).
    #[test]
    fn mathlive_and_other_spellings() {
        let lin = |src: &str| crate::math::to_linear(&parse_latex(src));
        assert_eq!(lin(r"\abs{x-1}"), lin(r"\left|x-1\right|"));
        assert_eq!(lin(r"\lvert x\rvert+\lVert v\rVert"), "|x|+‖v‖");
        assert_eq!(lin(r"a\nparallel b \backprime"), "a∦b‵");
        assert_eq!(lin(r"\infinity\cross 2"), "∞×2");
        assert_eq!(lin(r"\mathnormal{x}"), "x");
        let runs = parse_latex(r"\exponentialE^{\imaginaryI\pi}\differentialD x");
        assert!(
            matches!(&runs[0], MNode::Script { base, .. } if matches!(&base[0], MNode::Run(r) if r.text == "e" && r.sty == Some(MSty::Plain))),
            "{runs:?}"
        );
        for (src, sty, scr) in [
            (r"\emph{so it is}", MSty::Italic, MScr::Roman),
            (r"\textsf{so it is}", MSty::Plain, MScr::SansSerif),
            (r"\hbox{so it is}", MSty::Plain, MScr::Roman),
        ] {
            let a = parse_latex(src);
            assert!(matches!(a.as_slice(), [MNode::Run(r)] if r.text == "so it is" && r.nor && r.sty == Some(sty) && r.scr == scr), "{src}: {a:?}");
        }
        for (src, want) in [(r"\underrightarrow{AB}", '→'), (r"\underleftarrow{AB}", '←'), (r"\underleftrightarrow{AB}", '↔')] {
            assert!(matches!(parse_latex(src).as_slice(), [MNode::GroupChr { chr, top: false, .. }] if *chr == want), "{src}");
        }
        // The writer keeps its own names.
        assert_eq!(to_latex(&parse_latex(r"\infinity")), to_latex(&parse_latex(r"\infty")));
    }

    /// `\color` colours the rest of its group and `\textcolor` its argument, through structures;
    /// an inner colour wins and black is a colour like another. `\pmb` is bold.
    #[test]
    fn colours_scope_and_pmb_is_bold() {
        let colours = |src: &str| {
            let mut out = Vec::new();
            crate::math_tree::each_run_mut(&mut parse_latex(src), &mut |r| out.push((r.text.clone(), r.color)));
            out
        };
        let (red, blue) = (Some(Rgb(255, 0, 0)), Some(Rgb(0, 0, 255)));
        let nested = colours(r"\color{red}a{\color{blue}b}c");
        assert_eq!(nested, [("a".into(), red), ("b".into(), blue), ("c".into(), red)]);
        let scoped = colours(r"x\textcolor{#00f}{y}z{\color{black}w}v");
        assert_eq!(scoped, [("x".into(), None), ("y".into(), blue), ("z".into(), None), ("w".into(), Some(Rgb::BLACK)), ("v".into(), None)]);
        let structures = colours(r"\color[HTML]{FF0000}\frac{a}{b}^2");
        assert!(structures.len() == 3 && structures.iter().all(|(_, c)| *c == red), "{structures:?}");

        assert!(matches!(parse_latex(r"\pmb{x}").as_slice(), [MNode::Run(r)] if r.sty == Some(MSty::Bold)));
    }

    #[test]
    fn color_declarations_keep_the_preceding_script_base() {
        let red = Some(Rgb(255, 0, 0));
        let blue = Some(Rgb(0, 0, 255));
        let styled = |text, color| MNode::Run(MRun { color, ..MRun::new(text) });
        let expected = MNode::Script { kind: ScriptKind::Sup, base: vec![run("x")], sub: Vec::new(), sup: vec![styled("2", red)] };
        assert_eq!(parse_latex(r"x\color{red}^2"), vec![expected]);
        let expected = MNode::Script { kind: ScriptKind::SubSup, base: vec![run("x")], sub: vec![styled("a", red)], sup: vec![styled("2", blue)] };
        assert_eq!(parse_latex(r"x\color{red}_a\color{blue}^2"), vec![expected]);
    }

    /// A colour declaration between a multi-atom class wrapper and its script keeps the wrapper
    /// as the script base, and colours only the script.
    #[test]
    fn color_declarations_keep_the_class_wrapper_as_script_base() {
        let red = Some(Rgb(255, 0, 0));
        let blue = Some(Rgb(0, 0, 255));
        let styled = |text, color| MNode::Run(MRun { color, ..MRun::new(text) });
        let base = || vec![group(vec![run("ab")])];
        for class in ["mathord", "mathop", "mathbin", "mathrel", "mathopen", "mathclose", "mathpunct", "mathinner"] {
            let sup = MNode::Script { kind: ScriptKind::Sup, base: base(), sub: Vec::new(), sup: vec![styled("2", red)] };
            assert_eq!(parse_latex_checked(&format!(r"\{class}{{ab}}\color{{red}}^2")), Ok(vec![sup]), "{class}");
        }
        let sub = MNode::Script { kind: ScriptKind::Sub, base: base(), sub: vec![styled("1", red)], sup: Vec::new() };
        assert_eq!(parse_latex(r"\mathord{ab}\color[HTML]{FF0000}_1"), vec![sub]);
        let both = MNode::Script { kind: ScriptKind::SubSup, base: base(), sub: vec![styled("1", red)], sup: vec![styled("2", blue)] };
        assert_eq!(parse_latex(r"\mathord{ab}\color{red}_1\color{blue}^2"), vec![both.clone()]);
        assert_eq!(parse_latex(r"\mathord{ab}\color{red}\color{red}_1\color{blue}^2"), vec![both]);
        // A colour the wrapper already has stays; the new one goes to the script only.
        let kept = MNode::Script { kind: ScriptKind::Sup, base: vec![group(vec![styled("ab", blue)])], sub: Vec::new(), sup: vec![styled("2", red)] };
        assert_eq!(parse_latex(r"\color{blue}\mathord{ab}\color{red}^2"), vec![kept]);
        // Without a script after the declaration there is nothing to attach to the wrapper.
        assert!(!parse_latex(r"\mathord{ab}\color{red}c").iter().any(|n| matches!(n, MNode::Script { .. } | MNode::Delim { .. })));
    }

    /// The text and colour of every run, in tree order.
    fn run_colours(src: &str) -> Vec<(String, Option<Rgb>)> {
        let mut out = Vec::new();
        crate::math_tree::each_run_mut(&mut parse_latex(src), &mut |r| out.push((r.text.clone(), r.color)));
        out
    }

    /// A colour declaration between a limit-taking wrapper and its limit keeps the limit form.
    #[test]
    fn color_declarations_keep_limits_on_over_and_under_wrappers() {
        let red = Some(Rgb(255, 0, 0));
        for (cmd, script, upper) in [
            ("overbrace", '^', true),
            ("overparen", '^', true),
            ("overbracket", '^', true),
            ("underbrace", '_', false),
            ("underparen", '_', false),
            ("underbracket", '_', false),
        ] {
            let tree = parse_latex(&format!(r"\{cmd}{{x}}\color{{red}}{script}2 y"));
            let [MNode::Lim { upper: got, e, lim }, tail] = tree.as_slice() else { panic!("{cmd}: {tree:?}") };
            assert_eq!(*got, upper, "{cmd}");
            assert!(matches!(e.as_slice(), [MNode::GroupChr { .. }]), "{cmd}: {e:?}");
            assert!(matches!(lim.as_slice(), [MNode::Run(r)] if r.text == "2" && r.color == red), "{cmd}: {lim:?}");
            // The base keeps its colour, the declaration goes on for what follows.
            assert_eq!(
                run_colours(&format!(r"\{cmd}{{x}}\color{{red}}{script}2 y")),
                [("x".into(), None), ("2".into(), red), ("y".into(), red)],
                "{cmd}"
            );
            assert!(matches!(tail, MNode::Run(r) if r.text == "y" && r.color == red), "{cmd}: {tail:?}");
        }
        // The other script of a wrapper that takes the opposite one is still a plain script.
        assert!(matches!(parse_latex(r"\overbrace{x}\color{red}_2").as_slice(), [MNode::Script { kind: ScriptKind::Sub, .. }]));
    }

    /// A colour declaration after a function name colours its script and operand, not the name.
    #[test]
    fn color_declarations_after_function_names() {
        let red = Some(Rgb(255, 0, 0));
        let name = || vec![MNode::Run(MRun::plain("sin"))];
        let tree = parse_latex(r"\sin\color{red}^2 x+y");
        let [MNode::Func { name: n, e }, rest] = tree.as_slice() else { panic!("{tree:?}") };
        assert!(
            matches!(n.as_slice(), [MNode::Script { kind: ScriptKind::Sup, base, sup, .. }]
            if *base == name() && matches!(sup.as_slice(), [MNode::Run(r)] if r.text == "2" && r.color == red)),
            "{n:?}"
        );
        assert!(matches!(e.as_slice(), [MNode::Run(r)] if r.text == "x" && r.color == red), "{e:?}");
        assert!(matches!(rest, MNode::Run(r) if r.text == "+y" && r.color == red), "{rest:?}");
        // The same without a script, with a limit and after `\operatorname`.
        assert_eq!(run_colours(r"\sin\color{red}x"), [("sin".into(), None), ("x".into(), red)]);
        assert_eq!(run_colours(r"\sin^2\color{red}x"), [("sin".into(), None), ("2".into(), None), ("x".into(), red)]);
        assert_eq!(run_colours(r"\lim\color{red}_n x"), [("lim".into(), None), ("n".into(), red), ("x".into(), red)]);
        assert!(
            matches!(parse_latex(r"\lim\color{red}_n x").as_slice(), [MNode::Func { name, .. }] if matches!(name.as_slice(), [MNode::Lim { .. }]))
        );
        assert_eq!(run_colours(r"\operatorname*{foo}\color{red}_n x"), [("foo".into(), None), ("n".into(), red), ("x".into(), red)]);
        assert!(matches!(parse_latex(r"\operatorname*{foo}\color{red}_n x").as_slice(), [MNode::Lim { upper: false, .. }, _]));
        assert_eq!(run_colours(r"\operatorname{foo}\color{red}x"), [("foo".into(), None), ("x".into(), red)]);
        assert!(parse_latex_checked(r"\sin\color{red}^2 x").is_ok());
        // A script after the operand and a colour declaration goes on the operand, as in `\sin x^2`.
        assert!(
            matches!(parse_latex(r"\sin x\color{red}^2").as_slice(), [MNode::Func { e, .. }] if matches!(e.as_slice(), [MNode::Script { kind: ScriptKind::Sup, .. }]))
        );
        // The declaration ends with its group.
        assert_eq!(run_colours(r"{\sin\color{red}x}y"), [("sin".into(), None), ("x".into(), red), ("y".into(), None)]);
    }

    /// A function name or a command without its argument leaves the `}` that ends the group, so a
    /// colour stays inside its group.
    #[test]
    fn missing_operands_leave_the_group_end_alone() {
        let red = Some(Rgb(255, 0, 0));
        assert_eq!(run_colours(r"\textcolor{red}{\sin}x"), [("sin".into(), red), ("x".into(), None)]);
        assert_eq!(run_colours(r"{\color{red}\lim}x"), [("lim".into(), red), ("x".into(), None)]);
        assert_eq!(run_colours(r"\textcolor{red}{\sqrt}x"), [("x".into(), None)]);
        assert_eq!(run_colours(r"\textcolor{red}{\hat}x"), [("x".into(), None)]);
        // The same before `\right`, `&` and `\end`, where the operand is not the delimiter.
        let tree = parse_latex_checked(r"\left(\sin\right)x").unwrap();
        let [MNode::Delim { elems, .. }, MNode::Run(x)] = tree.as_slice() else { panic!("{tree:?}") };
        assert!(matches!(elems.as_slice(), [e] if matches!(e.as_slice(), [MNode::Run(r)] if r.text == "sin")), "{elems:?}");
        assert_eq!(x.text, "x");
        let tree = parse_latex(r"\begin{matrix}\sin & x\end{matrix}");
        let [MNode::Matrix { rows, .. }] = tree.as_slice() else { panic!("{tree:?}") };
        assert!(matches!(rows.as_slice(), [r] if r.len() == 2 && matches!(r[0].as_slice(), [MNode::Run(n)] if n.text == "sin")), "{rows:?}");
        // An operand that is there is still read.
        assert_eq!(run_colours(r"\textcolor{red}{\sin x}y"), [("sin".into(), red), ("x".into(), red), ("y".into(), None)]);
    }

    /// A colour declaration the operand of a function reads (`\mathord{ab}\color{red}`) colours the
    /// script after it, but not the operand.
    #[test]
    fn operand_colour_declarations_reach_the_scripts_of_a_function() {
        let red = Some(Rgb(255, 0, 0));
        let tree = parse_latex(r"\sin\mathord{ab}\color{red}^2");
        let [MNode::Func { e, .. }] = tree.as_slice() else { panic!("{tree:?}") };
        let [MNode::Script { kind: ScriptKind::Sup, base, sup, .. }] = e.as_slice() else { panic!("{e:?}") };
        assert_eq!(*base, vec![group(vec![run("ab")])]);
        assert_eq!(run_colours(r"\sin\mathord{ab}\color{red}^2"), [("sin".into(), None), ("ab".into(), None), ("2".into(), red)]);
        assert!(matches!(sup.as_slice(), [MNode::Run(r)] if r.text == "2" && r.color == red), "{sup:?}");
        // The colour goes on to what follows, as after any declaration.
        assert_eq!(
            run_colours(r"\sin\mathord{ab}\color{red}^2 y"),
            [("sin".into(), None), ("ab".into(), None), ("2".into(), red), ("y".into(), red)]
        );
    }

    /// Input past the length limit is dropped; the checked reader says so, the plain one goes on.
    #[test]
    fn checked_reader_reports_input_past_the_length_limit() {
        let at_limit = "x".repeat(MAX_INPUT_CHARS);
        assert_eq!(parse_latex_checked(&at_limit), Ok(parse_latex(&at_limit)));
        let over = "x".repeat(MAX_INPUT_CHARS + 1);
        assert_eq!(parse_latex_checked(&over), Err("The input past 20000 characters".into()));
        assert_eq!(parse_latex(&over), parse_latex(&at_limit));
        // A different loss before the limit is still the first one named.
        assert_eq!(parse_latex_checked(&format!(r"\foo {over}")), Err(r"The command \foo".into()));
    }

    /// A radical sign has no colour in the tree: a colour that covers a radical is reported by the
    /// checked reader. A colour inside the radical, or none, is carried.
    #[test]
    fn checked_reader_reports_a_colour_over_a_radical_sign() {
        let lost = Err("The colour of a radical sign".to_string());
        for src in [
            r"\textcolor{red}{\sqrt{x}}",
            r"\textcolor{green}{\sqrt{\textcolor{blue}{x}}}",
            r"\color{red}\sqrt[3]{x}",
            r"a\color{red}b\sqrt{x}",
            r"\textcolor{red}{\frac{1}{\sqrt{x}}}",
            r"\sin\color{red}\sqrt{x}",
            r"\sqrt{x}^2\color{red}\sqrt{y}",
        ] {
            assert_eq!(parse_latex_checked(src), lost, "{src}");
            assert!(!parse_latex(src).is_empty(), "{src}");
        }
        // The first loss stays the one named.
        assert_eq!(parse_latex_checked(r"\foo\textcolor{red}{\sqrt{x}}"), Err(r"The command \foo".to_string()));
        for src in [
            r"\sqrt{x}",
            r"\sqrt{\textcolor{blue}{x}}",
            r"\textcolor{red}{x}\sqrt{y}",
            r"\sqrt{\color{red}x}",
            r"\sqrt{x}\color{red}y",
            r"\sqrt[\textcolor{red}{3}]{x}",
        ] {
            assert!(parse_latex_checked(src).is_ok(), "{src}");
        }
    }

    /// An unknown command used as a delimiter is reported like any other lost command.
    #[test]
    fn checked_reader_reports_unknown_delimiter_commands() {
        for src in [
            r"\left\unknowncmd x\right)",
            r"\left( x\right\unknowncmd",
            r"\left( x\middle\unknowncmd y\right)",
            r"\bigl\unknowncmd x",
            r"\Bigr\unknowncmd x",
        ] {
            assert_eq!(parse_latex_checked(src), Err(r"The command \unknowncmd".into()), "{src}");
            assert!(!parse_latex(src).is_empty(), "{src}");
        }
        for src in
            [r"\left\lfloor x\right\rfloor", r"\left. x\right|", r"\left\{ x\middle\| y\right\}", r"\bigl\langle x\bigr\rangle", r"\Biggl\lVert x"]
        {
            assert!(parse_latex_checked(src).is_ok(), "{src}");
        }
    }

    /// The checked reader names what the tree can't carry; the plain one still reads it.
    #[test]
    fn checked_reader_reports_what_is_lost() {
        for (src, lost) in [
            (r"\large x", "text size command"),
            (r"\frac{\tiny a}{b}", "text size command"),
            (r"\scriptstyle x", "script style command"),
            (r"\href{https://example.org}{x}", "link"),
            (r"\foo x", "command \\foo"),
            (r"\color{nocolour}x", "colour nocolour"),
            (r"\color{transparent}x", "translucent colour"),
            (r"\textcolor{#ff000080}{x}", "translucent colour"),
            (r"\sqrt[\huge 3]{x}", "text size command"),
        ] {
            let err = parse_latex_checked(src).expect_err(src);
            assert!(err.contains(lost), "{src}: {err}");
            assert!(!parse_latex(src).is_empty(), "{src}");
        }
        for src in [r"\color{red}x", r"\displaystyle \frac{a}{b}", r"\hbox{ab}", r"\pmb{x}", r"\alpha+\sin x"] {
            assert!(parse_latex_checked(src).is_ok(), "{src}");
        }
    }

    #[test]
    fn checked_reader_reports_commands_lost_from_text_arguments() {
        for (src, lost) in [
            (r"\text{\large x}", r"The text size command \large"),
            (r"\textbf{\unknowncmd x}", r"The command \unknowncmd"),
            (r"\hbox{\href{u}{x}}", r"The link \href"),
            (r"\operatorname{\unknowncmd} x", r"The command \unknowncmd"),
            (r"x\tag{\large 1}", r"The text size command \large"),
            (r"\text{\scriptstyle \href{u}{x}}", r"The script style command \scriptstyle"),
            (r"\text{a\,b}", r"The command \,"),
            (r"\text{a\!b}", r"The command \!"),
        ] {
            assert_eq!(parse_latex_checked(src), Err(lost.into()), "{src}");
        }
        assert!(matches!(parse_latex(r"\text{\large x}").as_slice(), [MNode::Run(r)] if r.text == "large x"));
        let escaped = parse_latex_checked(r"\text{\alpha\& \% \_ \backslash{}\ a\~b}").unwrap();
        assert!(matches!(escaped.as_slice(), [MNode::Run(r)] if r.text == "α& % _ \\ a~b"));
    }

    #[test]
    fn checked_reader_reports_unsupported_environments() {
        let src = r"\begin{CD} A @>f>> B \end{CD}";
        assert_eq!(parse_latex_checked(src), Err("The environment CD".into()));
        assert!(matches!(parse_latex(src).as_slice(), [MNode::EqArr { .. }]));

        for supported in [
            r"\begin{pmatrix}a&b\\c&d\end{pmatrix}",
            r"\begin{cases}x&x>0\\0&x\le 0\end{cases}",
            r"\begin{aligned}[t]x&=1\\y&=2\end{aligned}",
            r"\begin{equation*}x=1\end{equation*}",
        ] {
            assert_eq!(parse_latex_checked(supported), Ok(parse_latex(supported)), "{supported}");
        }
    }

    #[test]
    fn latex_comments_discard_the_line_end_and_keep_escaped_percent() {
        for (src, expected) in [
            ("x% note\ny", run("xy")),
            ("x% note", run("x")),
            ("\\text{a% discarded } \\large\r\n  b}", MNode::Run(MRun { nor: true, sty: Some(MSty::Plain), ..MRun::new("ab") })),
            ("\\text% before opening brace\n{a b}", MNode::Run(MRun { nor: true, sty: Some(MSty::Plain), ..MRun::new("a b") })),
            (r"x\%y", run("x%y")),
            (r"\text{100\% sure}", MNode::Run(MRun { nor: true, sty: Some(MSty::Plain), ..MRun::new("100% sure") })),
        ] {
            assert_eq!(parse_latex_checked(src), Ok(vec![expected.clone()]), "{src}");
            assert_eq!(parse_latex(src), vec![expected], "{src}");
        }
    }

    #[test]
    fn checked_reader_accepts_math_class_wrappers_and_nbsp() {
        assert_eq!(parse_latex_checked(r"a\mathrel{=}b"), Ok(parse_latex("a=b")));
        let scripted = MNode::Script { kind: ScriptKind::Sup, base: vec![group(vec![run("ab")])], sub: Vec::new(), sup: vec![run("2")] };
        assert_eq!(parse_latex_checked(r"\mathord{ab}^2"), Ok(vec![scripted]));
        for class in ["mathord", "mathop", "mathbin", "mathrel", "mathopen", "mathclose", "mathpunct", "mathinner"] {
            assert_eq!(parse_latex_checked(&format!("\\{class}{{x}}")), Ok(vec![run("x")]));
        }
        assert_eq!(parse_latex_checked(r"a\nobreakspace b"), Ok(vec![run("a\u{A0}b")]));
        assert_eq!(parse_latex_checked(r"\text{a\nobreakspace{}b}"), Ok(parse_latex(r"\text{a~b}")));
    }

    #[test]
    fn math_run_nonbreaking_spaces_survive_serialization_at_run_and_equation_ends() {
        for (input, tex, text) in
            [(vec![run("a\u{A0}b")], "a~b", "a\u{A0}b"), (vec![run("a\u{A0}")], "a~", "a\u{A0}"), (vec![run("a"), run("\u{A0}")], "a~", "a\u{A0}")]
        {
            let emitted = to_latex(&input);
            assert_eq!(emitted, tex);
            assert_eq!(parse_latex_checked(&emitted), Ok(vec![run(text)]));
            let equation = crate::Math { nodes: input, ..Default::default() };
            let omml = crate::omml::write_str("", false, &equation, None);
            let imported = crate::omml::read_str(&omml).map(|math| to_latex(&math.nodes));
            assert_eq!(imported.as_deref(), Some(tex));
        }
    }

    #[test]
    fn nonbreaking_space_emission_leaves_normal_text_and_literal_controls_intact() {
        let text = MNode::Run(MRun { nor: true, sty: Some(MSty::Plain), ..MRun::new("a \u{A0}~ b\u{A0}") });
        let tex = to_latex(std::slice::from_ref(&text));
        assert_eq!(tex, "\\text{a \u{A0}\\~ b\u{A0}}");
        assert_eq!(parse_latex_checked(&tex), Ok(vec![text]));
        assert_eq!(to_latex(&[run("a b")]), "a b");
        assert_eq!(to_latex(&[run(r"\nbsp")]), r"\backslash nbsp");
        assert_eq!(parse_latex_checked(r"a\nbsp b"), Ok(vec![run("a\u{A0}b")]));
    }

    /// An operator name with a script still applies to its argument when the LaTeX is read back.
    #[test]
    fn operator_names_take_their_scripts_directly() {
        for src in [r"\sin^2\theta+\cos^2\theta=1", r"\log_2 x", r"\ln^{3}(x+1)"] {
            let tree = parse_latex(src);
            let tex = to_latex(&tree);
            assert_eq!(crate::math::to_linear(&parse_latex(&tex)), crate::math::to_linear(&tree), "{src}: {tex}");
            assert!(!tex.contains(r"{\sin }") && !tex.contains(r"{\log }"), "{tex}");
        }
        assert!(to_latex(&parse_latex(r"\sin^2\theta")).starts_with(r"\sin ^{2}"));
        // Other bases keep their braces.
        assert_eq!(to_latex(&parse_latex("x^2")), "{x}^{2}");
    }
}
