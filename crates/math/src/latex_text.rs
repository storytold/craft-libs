//! LaTeX math and the linear format converted as text, keeping the source's spacing: for LaTeX
//! documents, whose math should read back as it was written. [`crate::math_latex`] converts the
//! same two syntaxes through the equation tree.

/// Nesting limit for groups and arguments (hostile input).
const MAX_NEST: usize = 32;

// Each character the linear-format writer reads or copies: the input of every (nested) call, each
// group copied out, and each letter looked back at for a control word.
#[cfg(test)]
std::thread_local! {
    static LINEAR_READS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Counts `n` characters read by the linear-format writer (tests check that they stay linear).
fn linear_reads(n: usize) {
    #[cfg(test)]
    LINEAR_READS.with(|reads| reads.set(reads.get().saturating_add(n)));
    #[cfg(not(test))]
    let _ = n;
}

// ---------------------------------------------------------------------------------------------
// Equations: WordCraft keeps them in the linear format (`x=(-b±√(b^2-4ac))/2a`).

/// Symbols with a LaTeX command: (character, command without the backslash).
const MATH_SYMBOLS: &[(char, &str)] = &[
    ('α', "alpha"),
    ('β', "beta"),
    ('γ', "gamma"),
    ('δ', "delta"),
    ('ϵ', "epsilon"),
    ('ε', "varepsilon"),
    ('ζ', "zeta"),
    ('η', "eta"),
    ('θ', "theta"),
    ('ϑ', "vartheta"),
    ('ι', "iota"),
    ('κ', "kappa"),
    ('λ', "lambda"),
    ('μ', "mu"),
    ('ν', "nu"),
    ('ξ', "xi"),
    ('π', "pi"),
    ('ϖ', "varpi"),
    ('ρ', "rho"),
    ('ϱ', "varrho"),
    ('σ', "sigma"),
    ('ς', "varsigma"),
    ('τ', "tau"),
    ('υ', "upsilon"),
    ('ϕ', "phi"),
    ('φ', "varphi"),
    ('χ', "chi"),
    ('ψ', "psi"),
    ('ω', "omega"),
    ('Γ', "Gamma"),
    ('Δ', "Delta"),
    ('Θ', "Theta"),
    ('Λ', "Lambda"),
    ('Ξ', "Xi"),
    ('Π', "Pi"),
    ('Σ', "Sigma"),
    ('Υ', "Upsilon"),
    ('Φ', "Phi"),
    ('Ψ', "Psi"),
    ('Ω', "Omega"),
    ('±', "pm"),
    ('∓', "mp"),
    ('×', "times"),
    ('÷', "div"),
    ('⋅', "cdot"),
    ('·', "cdot"),
    ('∘', "circ"),
    ('∗', "ast"),
    ('≤', "leq"),
    ('≥', "geq"),
    ('≠', "neq"),
    ('≈', "approx"),
    ('≡', "equiv"),
    ('∼', "sim"),
    ('≃', "simeq"),
    ('≅', "cong"),
    ('∝', "propto"),
    ('≪', "ll"),
    ('≫', "gg"),
    ('∈', "in"),
    ('∉', "notin"),
    ('∋', "ni"),
    ('⊂', "subset"),
    ('⊃', "supset"),
    ('⊆', "subseteq"),
    ('⊇', "supseteq"),
    ('∪', "cup"),
    ('∩', "cap"),
    ('∖', "setminus"),
    ('∅', "emptyset"),
    ('∀', "forall"),
    ('∃', "exists"),
    ('¬', "neg"),
    ('∧', "wedge"),
    ('∨', "vee"),
    ('⊕', "oplus"),
    ('⊗', "otimes"),
    ('→', "to"),
    ('←', "leftarrow"),
    ('↔', "leftrightarrow"),
    ('⇒', "Rightarrow"),
    ('⇐', "Leftarrow"),
    ('⇔', "Leftrightarrow"),
    ('↦', "mapsto"),
    ('↑', "uparrow"),
    ('↓', "downarrow"),
    ('∑', "sum"),
    ('∏', "prod"),
    ('∐', "coprod"),
    ('∫', "int"),
    ('∬', "iint"),
    ('∭', "iiint"),
    ('∮', "oint"),
    ('⋃', "bigcup"),
    ('⋂', "bigcap"),
    ('∞', "infty"),
    ('∂', "partial"),
    ('∇', "nabla"),
    ('ℏ', "hbar"),
    ('ℓ', "ell"),
    ('ℵ', "aleph"),
    ('ℜ', "Re"),
    ('ℑ', "Im"),
    ('∠', "angle"),
    ('⊥', "perp"),
    ('∥', "parallel"),
    ('′', "prime"),
    ('…', "ldots"),
    ('⋯', "cdots"),
    ('⋮', "vdots"),
    ('⋱', "ddots"),
    ('⟨', "langle"),
    ('⟩', "rangle"),
    ('⌊', "lfloor"),
    ('⌋', "rfloor"),
    ('⌈', "lceil"),
    ('⌉', "rceil"),
    ('°', "circ"),
    ('•', "bullet"),
    ('⊤', "top"),
];

/// Extra input spellings mapped to the same symbols.
const MATH_ALIASES: &[(&str, char)] = &[
    ("le", '≤'),
    ("ge", '≥'),
    ("ne", '≠'),
    ("rightarrow", '→'),
    ("gets", '←'),
    ("land", '∧'),
    ("lor", '∨'),
    ("lnot", '¬'),
    ("dots", '…'),
    ("dotsc", '…'),
    ("dotsb", '⋯'),
    ("varnothing", '∅'),
    ("implies", '⇒'),
    ("iff", '⇔'),
    ("degree", '°'),
    ("lbrace", '{'),
    ("rbrace", '}'),
    ("vert", '|'),
    ("mid", '|'),
    ("Vert", '‖'),
    ("lvert", '|'),
    ("rvert", '|'),
    ("bot", '⊥'),
    ("hslash", 'ℏ'),
    ("colon", ':'),
];

/// Operator names written upright in both formats.
const MATH_FUNCTIONS: &[&str] = &[
    "sin", "cos", "tan", "cot", "sec", "csc", "arcsin", "arccos", "arctan", "sinh", "cosh", "tanh", "coth", "log", "ln", "lg", "exp", "lim",
    "liminf", "limsup", "min", "max", "sup", "inf", "det", "dim", "gcd", "deg", "arg", "ker", "Pr", "hom",
];

/// Control words an exported equation may carry besides the symbols and functions above (font
/// switches, delimiters, spacing).
const MATH_COMMANDS: &[&str] = &[
    "mathbb",
    "mathbf",
    "mathcal",
    "mathfrak",
    "mathit",
    "mathrm",
    "mathsf",
    "mathtt",
    "boldsymbol",
    "left",
    "right",
    "quad",
    "qquad",
    "displaystyle",
    "textstyle",
    "limits",
    "nolimits",
    "not",
];

/// May `\\name` from an equation's text be written to the exported file as a command? Only the
/// names known here. An equation's text comes from the document (a file someone else may have
/// made), and `\\input`, `\\write` or `\\def` in it would act on the machine of whoever compiles
/// the export.
fn known_math_command(name: &str) -> bool {
    math_symbol(name).is_some() || MATH_FUNCTIONS.contains(&name) || MATH_COMMANDS.contains(&name)
}

fn math_symbol(name: &str) -> Option<char> {
    MATH_SYMBOLS.iter().find(|(_, n)| *n == name).map(|(c, _)| *c).or_else(|| MATH_ALIASES.iter().find(|(n, _)| *n == name).map(|(_, c)| *c))
}

/// For every `l` in `chars`, the index of the `r` that closes it, found in one stack pass.
/// Looking groups up here keeps scanning linear: rescanning to the end of the input for every
/// unmatched `(` made long equations quadratic.
pub fn closers(chars: &[char], l: char, r: char) -> Vec<Option<usize>> {
    let mut out = vec![None; chars.len()];
    let mut open = Vec::new();
    for (i, c) in chars.iter().enumerate() {
        if *c == l {
            open.push(i);
        } else if *c == r
            && let Some(o) = open.pop()
            && let Some(slot) = out.get_mut(o)
        {
            *slot = Some(i);
        }
    }
    out
}

/// The balanced group opening at `open` (see [`closers`]): its content and the index after it.
pub fn balanced(chars: &[char], closers: &[Option<usize>], open: usize) -> Option<(String, usize)> {
    let close = (*closers.get(open)?)?;
    linear_reads(close.saturating_sub(open));
    Some((chars.get(open + 1..close).unwrap_or_default().iter().collect(), close + 1))
}

/// A linear-format equation as LaTeX math.
pub fn linear_to_latex(linear: &str) -> String {
    linear_to_latex_at(linear, 0)
}

fn linear_to_latex_at(linear: &str, depth: usize) -> String {
    let chars: Vec<char> = linear.chars().collect();
    linear_reads(chars.len());
    let parens = closers(&chars, '(', ')');
    let brackets = closers(&chars, '〖', '〗');
    let mut o = String::new();
    // Where the output ended after the last plain letter written below: while it still ends
    // there, its trailing letters are plain text, not a control word, and needn't be scanned.
    let mut plain_end = usize::MAX;
    let mut i = 0;
    let sub = |s: &str| if depth < MAX_NEST { linear_to_latex_at(s, depth + 1) } else { escape_math_text(s) };
    while let Some(&c) = chars.get(i) {
        // (a)/(b) → \frac{a}{b}
        // (The `/` is looked for before the group is copied out: copying every group of a deeply
        // nested equation only to find no `/` after it was quadratic.)
        if c == '('
            && let Some(Some(close)) = parens.get(i)
            && chars.get(close + 1) == Some(&'/')
            && let Some((num, after)) = balanced(&chars, &parens, i)
            && let Some((den, end)) = balanced(&chars, &parens, after + 1)
        {
            o.push_str(&format!("\\frac{{{}}}{{{}}}", sub(&num), sub(&den)));
            i = end;
            continue;
        }
        match c {
            '^' | '_' => {
                // Never `^^`: TeX reads `^^5c` as a backslash, which would start a command.
                if c == '^' && o.ends_with('^') {
                    o.push_str("{}");
                }
                o.push(c);
                match balanced(&chars, &parens, i + 1) {
                    Some((inner, end)) => {
                        o.push_str(&format!("{{{}}}", sub(&inner)));
                        i = end;
                    }
                    None => i += 1,
                }
                continue;
            }
            '√' => {
                match balanced(&chars, &parens, i + 1) {
                    Some((inner, end)) => {
                        match inner.split_once('&') {
                            Some((n, x)) => o.push_str(&format!("\\sqrt[{}]{{{}}}", sub(n), sub(x))),
                            None => o.push_str(&format!("\\sqrt{{{}}}", sub(&inner))),
                        }
                        i = end;
                    }
                    None => {
                        o.push_str("\\surd ");
                        i += 1;
                    }
                }
                continue;
            }
            '\\' => {
                // Linear format control words (`\alpha`) are LaTeX's too.
                let name: String = chars.iter().skip(i + 1).take_while(|c| c.is_ascii_alphabetic()).collect();
                if name.is_empty() {
                    o.push_str("\\backslash ");
                    i += 1;
                } else if !known_math_command(&name) {
                    // Not a command we know: written as the text it is.
                    o.push_str("\\backslash ");
                    o.push_str(&name);
                    i += 1 + name.len();
                } else {
                    o.push('\\');
                    o.push_str(&name);
                    i += 1 + name.len();
                    if chars.get(i).is_some_and(char::is_ascii_alphabetic) {
                        o.push(' ');
                    }
                }
                continue;
            }
            '#'..='&' => {
                o.push('\\');
                o.push(c);
            }
            // Invisible brackets (`〖a^b〗^c`, a script base that isn't simple) only group: a TeX
            // group. One without its partner shows nothing and is dropped.
            '〖' => {
                if let Some((inner, end)) = balanced(&chars, &brackets, i) {
                    o.push_str(&format!("{{{}}}", sub(&inner)));
                    i = end;
                    continue;
                }
            }
            '〗' => {}
            '{' => o.push_str("\\{"),
            '}' => o.push_str("\\}"),
            '~' => o.push_str("\\sim "),
            c => match MATH_SYMBOLS.iter().find(|(s, _)| *s == c) {
                Some((_, name)) => {
                    o.push('\\');
                    o.push_str(name);
                    // A control word needs a space only before a letter.
                    if chars.get(i + 1).is_some_and(char::is_ascii_alphabetic) {
                        o.push(' ');
                    }
                }
                None if c.is_control() => {}
                None => {
                    // A letter after a control word would extend it. The lookahead above only sees
                    // the next input character, so a character dropped in between (an unmatched
                    // `〖` or `〗`, a control character) would join `\in` and `put` into `\input`.
                    // Scanning only when other output came since the last plain letter keeps a long
                    // run of letters linear.
                    if c.is_ascii_alphabetic() && o.len() != plain_end && ends_with_control_word(&o) {
                        o.push(' ');
                    }
                    o.push(c);
                    if c.is_ascii_alphabetic() {
                        plain_end = o.len();
                    }
                }
            },
        }
        i += 1;
    }
    o.trim().to_string()
}

/// Does `o` end in a control word (`\` and letters), which a following letter would extend?
fn ends_with_control_word(o: &str) -> bool {
    let head = o.trim_end_matches(|c: char| c.is_ascii_alphabetic());
    linear_reads(o.len() - head.len() + 1);
    head.len() < o.len() && head.ends_with('\\')
}

fn escape_math_text(s: &str) -> String {
    let mut o = String::new();
    for c in s.chars().filter(|c| !matches!(c, '{' | '}' | '\\' | '$' | '%' | '#' | '&' | '〖' | '〗') && !c.is_control()) {
        // Never `^^` (see `linear_to_latex_at`).
        if c == '^' && o.ends_with('^') {
            continue;
        }
        o.push(c);
    }
    o
}

/// LaTeX math as a linear-format equation.
pub fn latex_to_linear(src: &str) -> String {
    let toks = math_tokens(src);
    let mut pos = 0;
    let s = math_seq(&toks, &mut pos, 0, false);
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[derive(Clone, Debug, PartialEq)]
enum MTok {
    Cmd(String),
    Open,
    Close,
    OptOpen,
    OptClose,
    Char(char),
}

fn math_tokens(src: &str) -> Vec<MTok> {
    let chars: Vec<char> = src.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while let Some(&c) = chars.get(i) {
        match c {
            '\\' => {
                let name: String = chars.iter().skip(i + 1).take_while(|c| c.is_ascii_alphabetic()).collect();
                if name.is_empty() {
                    if let Some(&n) = chars.get(i + 1) {
                        out.push(MTok::Cmd(n.to_string()));
                    }
                    i += 2;
                } else {
                    i += 1 + name.len();
                    out.push(MTok::Cmd(name));
                }
            }
            '{' => {
                out.push(MTok::Open);
                i += 1;
            }
            '}' => {
                out.push(MTok::Close);
                i += 1;
            }
            '[' => {
                out.push(MTok::OptOpen);
                i += 1;
            }
            ']' => {
                out.push(MTok::OptClose);
                i += 1;
            }
            '%' => {
                // A comment, to the end of the line.
                while chars.get(i).is_some_and(|c| *c != '\n') {
                    i += 1;
                }
            }
            c => {
                out.push(MTok::Char(if c.is_whitespace() { ' ' } else { c }));
                i += 1;
            }
        }
    }
    out
}

/// One argument: a `{…}` group or a single token.
fn math_arg(t: &[MTok], pos: &mut usize, depth: usize) -> String {
    while t.get(*pos) == Some(&MTok::Char(' ')) {
        *pos += 1;
    }
    match t.get(*pos) {
        Some(MTok::Open) => {
            *pos += 1;
            let s = math_seq(t, pos, depth + 1, false);
            if t.get(*pos) == Some(&MTok::Close) {
                *pos += 1;
            }
            s
        }
        Some(MTok::Close) | None => String::new(),
        Some(_) => {
            let end = *pos + 1;
            let mut p = *pos;
            let s = math_seq(t.get(..end).unwrap_or_default(), &mut p, depth + 1, false);
            *pos = end;
            s
        }
    }
}

/// An optional `[…]` argument.
fn math_opt(t: &[MTok], pos: &mut usize, depth: usize) -> Option<String> {
    if t.get(*pos) != Some(&MTok::OptOpen) {
        return None;
    }
    *pos += 1;
    let s = math_seq(t, pos, depth + 1, true);
    if t.get(*pos) == Some(&MTok::OptClose) {
        *pos += 1;
    }
    Some(s)
}

/// Parenthesise a fraction part or script unless it is a single symbol.
fn wrap_part(s: &str) -> String {
    let s = s.trim();
    if s.chars().count() == 1 || (!s.is_empty() && s.chars().all(|c| c.is_ascii_digit())) { s.to_string() } else { format!("({s})") }
}

/// Do the tokens from `pos` on typeset nothing: spaces and `\label`s?
fn shows_nothing(t: &[MTok], mut pos: usize) -> bool {
    while let Some(tok) = t.get(pos) {
        match tok {
            MTok::Char(c) if c.is_whitespace() => pos += 1,
            MTok::Cmd(name) if name == "label" => {
                pos += 1;
                while matches!(t.get(pos), Some(MTok::Char(c)) if c.is_whitespace()) {
                    pos += 1;
                }
                // Its name, up to the brace closing it (a label holds no group), or one character.
                if t.get(pos) == Some(&MTok::Open) {
                    while t.get(pos).is_some_and(|x| *x != MTok::Close) {
                        pos += 1;
                    }
                }
                pos += 1;
            }
            _ => return false,
        }
    }
    true
}

/// Has the equation several rows (`\\` outside an inner environment, as in an `align`)?
fn has_rows(t: &[MTok]) -> bool {
    let mut inner = 0usize;
    t.iter().any(|tok| {
        match tok {
            MTok::Cmd(name) if name == "begin" => inner = inner.saturating_add(1),
            MTok::Cmd(name) if name == "end" => inner = inner.saturating_sub(1),
            // A group may break its own lines (`\substack{i\\j}`).
            MTok::Open => inner = inner.saturating_add(1),
            MTok::Close => inner = inner.saturating_sub(1),
            MTok::Cmd(name) => return inner == 0 && matches!(name.as_str(), "\\" | "cr"),
            _ => {}
        }
        false
    })
}

/// The `2` or `1.2` of an equation number `(2)` or `(1.2)`; `None` for other text.
pub fn equation_number(text: &str) -> Option<&str> {
    let number = text.trim().strip_prefix('(')?.strip_suffix(')')?;
    let plain = |c: char| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | ':' | '\u{2013}' | '\u{2014}');
    (!number.is_empty() && number.len() <= 40 && number.chars().all(plain)).then_some(number)
}

fn math_seq(t: &[MTok], pos: &mut usize, depth: usize, in_opt: bool) -> String {
    let mut o = String::new();
    while let Some(tok) = t.get(*pos) {
        match tok {
            MTok::Close => break,
            MTok::OptClose if in_opt => break,
            MTok::Open => {
                *pos += 1;
                if depth < MAX_NEST {
                    o.push_str(&math_seq(t, pos, depth + 1, false));
                }
                if t.get(*pos) == Some(&MTok::Close) {
                    *pos += 1;
                }
                continue;
            }
            MTok::OptOpen => o.push('['),
            MTok::OptClose => o.push(']'),
            MTok::Char('^') | MTok::Char('_') => {
                let c = if *tok == MTok::Char('^') { '^' } else { '_' };
                *pos += 1;
                let a = if depth < MAX_NEST { math_arg(t, pos, depth) } else { String::new() };
                o.push(c);
                o.push_str(&wrap_part(&a));
                continue;
            }
            MTok::Char('&') => o.push(' '),
            MTok::Char('~') => o.push(' '),
            MTok::Char(c) => o.push(*c),
            MTok::Cmd(name) => {
                *pos += 1;
                let name = name.as_str();
                if depth >= MAX_NEST {
                    continue;
                }
                match name {
                    "frac" | "dfrac" | "tfrac" | "cfrac" => {
                        let a = math_arg(t, pos, depth);
                        let b = math_arg(t, pos, depth);
                        o.push_str(&format!("{}/{}", wrap_part(&a), wrap_part(&b)));
                    }
                    "binom" | "dbinom" | "tbinom" => {
                        let a = math_arg(t, pos, depth);
                        let b = math_arg(t, pos, depth);
                        o.push_str(&format!("({a}¦{b})"));
                    }
                    "sqrt" => {
                        let n = math_opt(t, pos, depth);
                        let a = math_arg(t, pos, depth);
                        match n {
                            Some(n) => o.push_str(&format!("√({n}&{a})")),
                            None => o.push_str(&format!("√({a})")),
                        }
                    }
                    "left" | "right" | "middle" | "big" | "Big" | "bigg" | "Bigg" | "bigl" | "Bigl" | "biggl" | "Biggl" | "bigr" | "Bigr"
                    | "biggr" | "Biggr" | "bigm" | "Bigm" | "biggm" | "Biggm" => {
                        // Keep the delimiter, drop the sizing; `\left.` is no delimiter.
                        if t.get(*pos) == Some(&MTok::Char('.')) {
                            *pos += 1;
                        }
                    }
                    "text" | "textrm" | "textit" | "textbf" | "mathrm" | "mathit" | "mathbf" | "mathsf" | "mathtt" | "mathcal" | "mathbb"
                    | "mathfrak" | "boldsymbol" | "bm" | "pmb" | "operatorname" | "mbox" | "hbox" | "displaystyle" | "textstyle" | "scriptstyle" => {
                        if t.get(*pos) == Some(&MTok::Open) || !matches!(name, "displaystyle" | "textstyle" | "scriptstyle") {
                            let a = math_arg(t, pos, depth);
                            o.push_str(&a);
                        }
                    }
                    "overline" | "bar" => o.push_str(&format!("{}¯", wrap_part(&math_arg(t, pos, depth)))),
                    "hat" | "widehat" => o.push_str(&format!("{}̂", math_arg(t, pos, depth))),
                    "tilde" | "widetilde" => o.push_str(&format!("{}̃", math_arg(t, pos, depth))),
                    "vec" => o.push_str(&format!("{}⃗", math_arg(t, pos, depth))),
                    "dot" => o.push_str(&format!("{}̇", math_arg(t, pos, depth))),
                    "ddot" => o.push_str(&format!("{}̈", math_arg(t, pos, depth))),
                    "acute" => o.push_str(&format!("{}́", math_arg(t, pos, depth))),
                    "grave" => o.push_str(&format!("{}̀", math_arg(t, pos, depth))),
                    "breve" => o.push_str(&format!("{}̆", math_arg(t, pos, depth))),
                    "check" => o.push_str(&format!("{}̌", math_arg(t, pos, depth))),
                    "pmod" => {
                        let a = math_arg(t, pos, depth);
                        o.push_str(&format!(" (mod {a})"));
                    }
                    "bmod" => o.push_str(" mod "),
                    "begin" | "end" => {
                        // Inner environments (`matrix`, `cases`, `aligned`…): keep the content.
                        let _ = math_arg(t, pos, depth);
                        if name == "begin" {
                            let _ = math_opt(t, pos, depth);
                        }
                    }
                    "," | ";" | ":" | "quad" | "qquad" | " " | "enspace" | "thinspace" => o.push(' '),
                    "!" | "limits" | "nolimits" | "nonumber" | "notag" => {}
                    "\\" | "cr" => o.push(' '),
                    "{" | "}" | "%" | "#" | "&" | "$" | "_" => o.push_str(name),
                    "label" => {
                        let _ = math_arg(t, pos, depth);
                    }
                    // The number of the whole equation, at its end: the linear format's `#(1)`.
                    // A row's own number among several rows has no place there and is left out,
                    // as is one that isn't shown as a number in parentheses.
                    "tag" => {
                        let starred = t.get(*pos) == Some(&MTok::Char('*'));
                        *pos += usize::from(starred);
                        let number = math_arg(t, pos, depth);
                        let shown = if starred { number.trim().to_string() } else { format!("({})", number.trim()) };
                        if depth == 0 && equation_number(&shown).is_some() && shows_nothing(t, *pos) && !has_rows(t) {
                            o.push('#');
                            o.push_str(&shown);
                        }
                    }
                    n if MATH_FUNCTIONS.contains(&n) => {
                        o.push_str(n);
                        o.push(' ');
                    }
                    n => match math_symbol(n) {
                        Some(c) => o.push(c),
                        // Linear format knows LaTeX-style control words too.
                        None => {
                            o.push('\\');
                            o.push_str(n);
                            o.push(' ');
                        }
                    },
                }
                continue;
            }
        }
        *pos += 1;
    }
    o
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn math_conversions() {
        for (tex, linear) in [
            (r"\frac{1}{2}", "1/2"),
            (r"a+b \tag{1.2}", "a+b #(1.2)"),
            (r"a+b \tag*{(A)}", "a+b #(A)"),
            (r"a \tag{1} \\ b", "a b"),
            (r"a&=b \tag{1}\\c&=d \tag{2}", "a =b c =d"),
            (r"x=1 \tag{2}\label{eq:x} ", "x=1 #(2)"),
            (r"x=1 \tag{2}\label {eq:x}", "x=1 #(2)"),
            (r"x=1 \tag{2}\label x + y", "x=1 + y"),
            (r"x \tag*{A}", "x"),
            (r"\sum_{\substack{i\\j}} x \tag{4}", r"∑_(\substack i j) x #(4)"),
            (r"\begin{matrix}a\\b\end{matrix} \tag{3}", "a b #(3)"),
            (r"x_{i}^{2}", "x_i^2"),
            (r"x^{10}", "x^10"),
            (r"e^{i\pi}", "e^(iπ)"),
            (r"\sqrt[3]{x}", "√(3&x)"),
            (r"\left( a \right)", "( a )"),
            (r"\sin x + \text{if } y", "sin x + if y"),
            (r"a \cdot b \times c \neq d", "a ⋅ b × c ≠ d"),
            (r"a \bullet b", "a • b"),
            (r"x \top y \bot z", "x ⊤ y ⊥ z"),
            (r"f \colon X \to Y", "f : X → Y"),
            (r"\hbar \hslash", "ℏ ℏ"),
            (r"\bm{v}", "v"),
            (r"\acute{x} \grave{y} \breve{z} \check{w}", "x́ ỳ z̆ w̌"),
            (r"a \equiv b \pmod{m}", "a ≡ b (mod m)"),
            (r"a \bmod b", "a mod b"),
            (r"\unknowncmd", r"\unknowncmd"),
        ] {
            assert_eq!(latex_to_linear(tex), linear, "{tex}");
        }
        for (linear, tex) in [
            ("x=(-b±√(b^2-4ac))/(2a)", r"x=\frac{-b\pm\sqrt{b^2-4ac}}{2a}"),
            ("α ≤ β", r"\alpha \leq \beta"),
            ("αβ", r"\alpha\beta"),
            ("πr", r"\pi r"),
            ("a • b", r"a \bullet b"),
            ("x ⊤ y", r"x \top y"),
            ("a_(i+1)", r"a_{i+1}"),
            ("50% & #", r"50\% \& \#"),
            ("√(3&x)", r"\sqrt[3]{x}"),
        ] {
            assert_eq!(linear_to_latex(linear), tex, "{linear}");
        }
    }

    /// #4076: every delimiter-sizing command is dropped on import with its delimiter kept, so a
    /// save writes the delimiter and not `\backslash biggl`, and a second save writes the same.
    #[test]
    fn delimiter_sizes_are_dropped_and_saves_are_stable() {
        for size in ["big", "Big", "bigg", "Bigg"] {
            for side in ["", "l", "r", "m"] {
                let src = format!(r"\{size}{side}( x \{size}{side}| y \{size}{side})");
                let linear = latex_to_linear(&src);
                assert!(!linear.contains('\\') && linear.contains('(') && linear.contains('|'), "{src} → {linear}");
                let first = linear_to_latex(&linear);
                assert!(!first.contains("backslash"), "{src} → {first}");
                assert_eq!(linear_to_latex(&latex_to_linear(&first)), first, "{src}, saved twice");
            }
        }
    }

    /// Characters read and copied while converting `linear`, counted rather than timed.
    fn reads(linear: &str) -> usize {
        LINEAR_READS.with(|reads| reads.set(0));
        let _ = linear_to_latex(linear);
        LINEAR_READS.with(std::cell::Cell::get)
    }

    /// Unmatched and deeply nested groups convert in linear time; nothing the text says becomes a
    /// TeX command (from WordCraft's cross-format tests).
    #[test]
    fn hostile_math_is_linear_and_carries_no_commands() {
        assert_eq!(linear_to_latex(&"(".repeat(200_000)).len(), 200_000);
        let nested = format!("{}x{}", "(".repeat(100_000), ")".repeat(100_000));
        assert_eq!(linear_to_latex(&nested).len(), 200_001);
        let cases: [fn(usize) -> String; 3] =
            [|n| "(".repeat(n), |n| format!("{}x{}", "(".repeat(n), ")".repeat(n)), |n| format!("{}x{}/y", "(".repeat(n), ")".repeat(n))];
        for (shape, make) in cases.into_iter().enumerate() {
            let (small, large) = (reads(&make(1_000)), reads(&make(8_000)));
            // Each character is read a few times at most; copying every group of a nested
            // equation reads tens of millions at 8,000 levels.
            let size = make(8_000).chars().count();
            assert!(small > 0 && large <= size * 4, "shape {shape}: {large} characters read for {size}");
            assert!(large <= small * 16, "shape {shape}: {small} characters read at 1,000, {large} at 8,000");
        }
        let tex = linear_to_latex("\\input secret.txt \\immediate\\write18");
        assert!(!tex.contains("\\input") && !tex.contains("\\write") && tex.contains("\\backslash input"), "{tex}");
        for linear in ["a^^5cinput", "x^(^^5cinput)"] {
            assert!(!linear_to_latex(linear).contains("^^"), "{linear}");
        }
    }

    /// A character the export drops (an unmatched invisible bracket, a control character) must not
    /// join a control word to the letters after it: `\in〗put` would otherwise be `\input`.
    #[test]
    fn a_dropped_character_does_not_join_a_command_to_the_next_letters() {
        for linear in ["\\in〗put x", "\\in〖put x", "∈〗put x", "∈〖put x", "\\in\u{1}put x", "∈\u{1}put x", "\\in〗〗〖put"] {
            let tex = linear_to_latex(linear);
            assert!(!tex.contains("\\input"), "{linear:?} → {tex}");
            assert!(tex.starts_with("\\in put"), "{linear:?} → {tex}");
        }
        // A command followed by a letter directly is still separated, and grouping still works.
        assert_eq!(linear_to_latex("∈x"), "\\in x");
        assert_eq!(linear_to_latex("〖a+b〗^2"), "{a+b}^2");
        // The check stays linear: a long run of letters, plain or after a command, is one pass.
        for make in [|n: usize| "a".repeat(n), |n: usize| format!("∈〗{}", "a".repeat(n))] {
            let (small, large) = (reads(&make(1_000)), reads(&make(8_000)));
            assert!(small > 0 && large <= 8_002 * 4, "{large} characters read for 8,000 letters");
            assert!(large <= small * 16, "{small} characters read for 1,000 letters, {large} for 8,000");
        }
        let letters = "a".repeat(400_000);
        assert_eq!(linear_to_latex(&letters).len(), 400_000);
        assert_eq!(linear_to_latex(&format!("∈〗{letters}")), format!("\\in {letters}"));
    }
}
