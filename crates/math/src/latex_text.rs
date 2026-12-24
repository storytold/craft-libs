//! LaTeX math and the linear format converted as text, keeping the source's spacing: for LaTeX
//! documents, whose math should read back as it was written. [`crate::math_latex`] converts the
//! same two syntaxes through the equation tree.

use crate::math::{MClass, math_class};
use crate::math_linear::{closer, is_boundary, is_closer, is_combining, is_prefix};

/// Nesting limit for groups and arguments (hostile input).
const MAX_NEST: usize = 32;

// Each character the linear-format writer reads or copies: the input of every (nested) call, each
// group copied out, and each letter looked back at for a control word. The reader counts what
// `settle_fractions` copies.
#[cfg(test)]
std::thread_local! {
    static LINEAR_READS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Counts `n` characters read or copied (tests check that they stay linear).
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

/// Length of the longest of [`MATH_FUNCTIONS`].
const MAX_FUNCTION_NAME: usize = 6;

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

/// Font switches that act on the rest of their group (`{\rm d}`).
const STYLE_SWITCHES: &[&str] = &["rm", "bf", "it", "sf", "tt", "cal"];

/// Marks around a fraction while an equation is read: opening, between its halves, closing. They
/// are noncharacters, dropped from the source, and `settle_fractions` replaces them all.
const FRACTION_OPEN: char = '\u{FDD0}';
const FRACTION_BAR: char = '\u{FDD1}';
const FRACTION_CLOSE: char = '\u{FDD2}';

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
            && is_unscripted_group(&chars, &parens, close + 2)
            && let Some((num, after)) = balanced(&chars, &parens, i)
            && let Some((den, end)) = balanced(&chars, &parens, after + 1)
        {
            // Set apart from a factor before it, as `latex_to_linear` does.
            if i.checked_sub(1).and_then(|k| chars.get(k)).is_some_and(|c| ends_factor(*c)) {
                o.push(' ');
            }
            o.push_str(&format!("\\frac{{{}}}{{{}}}", sub(&num), sub(&den)));
            i = end;
            continue;
        }
        // A script takes no bare command as its operand, so these stay text there.
        if !o.ends_with(is_script) {
            if let Some((command, base, text, end)) = limit_at(&chars, &parens, &brackets, i) {
                o.push_str(&format!("\\{command}{{{}}}{{{}}}", sub(&text), sub(&base)));
                i = end;
                continue;
            }
            if c == '▁'
                && is_unscripted_group(&chars, &parens, i + 1)
                && let Some((inner, end)) = balanced(&chars, &parens, i + 1)
            {
                o.push_str(&format!("\\underline{{{}}}", sub(&inner)));
                i = end;
                continue;
            }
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

/// Is there a `(…)` at `open` with no script right after it? The linear format reads a script there
/// as part of the denominator or the underlined text (`a/(b)^2` is a over b²).
fn is_unscripted_group(chars: &[char], parens: &[Option<usize>], open: usize) -> bool {
    parens.get(open).copied().flatten().is_some_and(|close| !chars.get(close + 1).copied().is_some_and(is_script))
}

/// The base with a `(…)` above or below it that starts at `i`, in the forms `with_limit` writes:
/// its command, base and text, and the index after it.
fn limit_at(chars: &[char], parens: &[Option<usize>], brackets: &[Option<usize>], i: usize) -> Option<(&'static str, String, String, usize)> {
    let c = *chars.get(i)?;
    let base_end = match c {
        '(' => (*parens.get(i)?)? + 1,
        '〖' => (*brackets.get(i)?)? + 1,
        c if is_operator(c) => i + 1,
        _ => i + chars.iter().skip(i).take(MAX_FUNCTION_NAME).take_while(|c| c.is_ascii_alphabetic()).count(),
    };
    let command = match chars.get(base_end)? {
        '┴' => "overset",
        '┬' => "underset",
        _ => return None,
    };
    // Looked for before the base is copied: copying each group of a nested equation is quadratic.
    (*parens.get(base_end + 1)?)?;
    let name: String = chars.get(i..base_end)?.iter().collect();
    let base = if is_bare_base(&name) { name } else { balanced(chars, parens, i).or_else(|| balanced(chars, brackets, i))?.0 };
    let (text, end) = balanced(chars, parens, base_end + 1)?;
    Some((command, base, text, end))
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
    let mut s = math_seq(&toks, &mut pos, 0, &MTok::Close);
    // A `}` too many, or one of a group past the nesting limit: what follows it is still read.
    while toks.get(pos) == Some(&MTok::Close) {
        pos += 1;
        s.push_str(&math_seq(&toks, &mut pos, 0, &MTok::Close));
    }
    settle_fractions(&s).split_whitespace().collect::<Vec<_>>().join(" ")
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
    let chars: Vec<char> = src.chars().filter(|c| !matches!(c, FRACTION_OPEN..=FRACTION_CLOSE)).collect();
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

fn is_command(tok: Option<&MTok>, name: &str) -> bool {
    matches!(tok, Some(MTok::Cmd(n)) if n == name)
}

fn is_style_switch(tok: &MTok) -> bool {
    matches!(tok, MTok::Cmd(name) if STYLE_SWITCHES.contains(&name.as_str()))
}

/// The end of an alignment cell or row: `&`, `\\` or `\cr`.
fn is_cell_end(tok: &MTok) -> bool {
    *tok == MTok::Char('&') || matches!(tok, MTok::Cmd(name) if matches!(name.as_str(), "\\" | "cr"))
}

fn skip_spaces(t: &[MTok], pos: &mut usize) {
    while t.get(*pos) == Some(&MTok::Char(' ')) {
        *pos += 1;
    }
}

/// Skips the `.` of `\left.`, which is no delimiter, and tells if there was one.
fn skip_empty_delimiter(t: &[MTok], pos: &mut usize) -> bool {
    let empty = t.get(*pos) == Some(&MTok::Char('.'));
    *pos += usize::from(empty);
    empty
}

/// Is a script next, after any spaces?
fn script_follows(t: &[MTok], pos: usize) -> bool {
    let mut next = pos;
    skip_spaces(t, &mut next);
    matches!(t.get(next), Some(MTok::Char('^' | '_')))
}

/// One argument: a `{…}` group or a single token. A font switch before it is dropped.
fn math_arg(t: &[MTok], pos: &mut usize, depth: usize) -> String {
    while t.get(*pos).is_some_and(|tok| *tok == MTok::Char(' ') || is_style_switch(tok)) {
        *pos += 1;
    }
    match t.get(*pos) {
        Some(MTok::Open) => {
            *pos += 1;
            let s = math_seq(t, pos, depth + 1, &MTok::Close);
            if t.get(*pos) == Some(&MTok::Close) {
                *pos += 1;
            }
            s
        }
        Some(MTok::Close) | None => String::new(),
        Some(_) => {
            let end = *pos + 1;
            let mut p = *pos;
            let s = math_seq(t.get(..end).unwrap_or_default(), &mut p, depth + 1, &MTok::Close);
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
    let s = math_seq(t, pos, depth + 1, &MTok::OptClose);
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

/// A fraction between marks, for `settle_fractions` to write once what is beside it is known.
fn marked_fraction(num: &str, den: &str) -> String {
    format!("{FRACTION_OPEN}{}{FRACTION_BAR}{}{FRACTION_CLOSE}", settle_fractions(num).trim(), settle_fractions(den).trim())
}

/// Writes the marked fractions. One with a factor or a script beside it is `(a)/(b)`, set apart, so
/// that only its own halves are read as its parts.
fn settle_fractions(marked: &str) -> String {
    linear_reads(marked.len());
    let mut o = String::new();
    let mut rest = marked;
    while let Some((before, after)) = rest.split_once(FRACTION_OPEN)
        && let Some((num, after)) = after.split_once(FRACTION_BAR)
        && let Some((den, after)) = after.split_once(FRACTION_CLOSE)
    {
        o.push_str(before);
        rest = after;
        let factor_before = o.trim_end().chars().next_back().is_some_and(ends_factor);
        let factor_after = rest.chars().find(|c| !matches!(c, ' ' | '〗')).is_some_and(starts_factor);
        if rest.trim_start().starts_with(is_script) {
            o.push_str(&format!("〖({num})/({den})〗"));
            rest = rest.trim_start();
        } else if factor_before {
            o.push_str(&format!(" ({num})/({den})"));
        } else if factor_after || continues_number(rest) || num.is_empty() || den.is_empty() {
            o.push_str(&format!("({num})/({den})"));
        } else {
            o.push_str(&format!("{}/{}", wrap_part(num), wrap_part(den)));
        }
    }
    o + rest
}

fn is_script(c: char) -> bool {
    matches!(c, '^' | '_')
}

/// Would `rest`, right after a fraction, be read as decimals of its denominator (`1/2,5`)?
fn continues_number(rest: &str) -> bool {
    rest.strip_prefix(['.', ',']).is_some_and(|decimals| decimals.starts_with(|c: char| c.is_ascii_digit()))
}

/// Would `c`, right after a fraction, be read as part of its denominator?
fn starts_factor(c: char) -> bool {
    !is_boundary(c) && !is_combining(c) && c != '.'
}

/// Would `c`, right before a fraction, be read as part of its numerator?
fn ends_factor(c: char) -> bool {
    is_closer(c) || is_combining(c) || starts_factor(c) && closer(c).is_none() && !is_prefix(c) && !matches!(c, '┴' | '┬' | '|' | '‖')
}

/// Is `c` a relation or a binary operator?
fn is_operator(c: char) -> bool {
    matches!(math_class(c), MClass::Bin | MClass::Rel)
}

/// Is `base` a function name or one operator? Those keep their meaning only without parentheses.
fn is_bare_base(base: &str) -> bool {
    MATH_FUNCTIONS.contains(&base) || base.chars().count() == 1 && base.chars().all(is_operator)
}

/// `base` with `text` above (`┴`) or below (`┬`) it.
fn with_limit(base: &str, mark: char, text: &str) -> String {
    let (base, text) = (base.trim(), text.trim());
    if is_bare_base(base) { format!("{base}{mark}({text})") } else { format!("({base}){mark}({text})") }
}

/// Does a script after `{group}` need the group kept? One symbol or word reads the same without.
fn needs_grouping(group: &str) -> bool {
    let mut symbols = group.trim().chars().filter(|c| !is_combining(*c));
    symbols.clone().count() > 1 && !symbols.all(char::is_alphanumeric)
}

/// Everything up to `end`: cells, each read on its own, since `\over` divides only its cell.
fn math_seq(t: &[MTok], pos: &mut usize, depth: usize, end: &MTok) -> String {
    let mut o = math_cell(t, pos, depth, end);
    while t.get(*pos).is_some_and(is_cell_end) {
        *pos += 1;
        o.push(' ');
        o.push_str(&math_cell(t, pos, depth, end));
    }
    o
}

/// One cell: `a \over b` is a fraction of all that is before and after. TeX reports a second
/// `\over` as an error and goes on without it.
fn math_cell(t: &[MTok], pos: &mut usize, depth: usize, end: &MTok) -> String {
    let num = math_items(t, pos, depth, end);
    if !is_command(t.get(*pos), "over") {
        return num;
    }
    let mut den = String::new();
    while is_command(t.get(*pos), "over") {
        *pos += 1;
        den.push_str(&math_items(t, pos, depth, end));
    }
    marked_fraction(&num, &den)
}

fn math_items(t: &[MTok], pos: &mut usize, depth: usize, end: &MTok) -> String {
    let mut o = String::new();
    while let Some(tok) = t.get(*pos) {
        if tok == end || is_cell_end(tok) || is_command(Some(tok), "over") {
            break;
        }
        match tok {
            MTok::Close => break,
            MTok::Open => {
                *pos += 1;
                let group = if depth < MAX_NEST { math_seq(t, pos, depth + 1, &MTok::Close) } else { String::new() };
                if t.get(*pos) == Some(&MTok::Close) {
                    *pos += 1;
                }
                if needs_grouping(&group) && script_follows(t, *pos) {
                    skip_spaces(t, pos);
                    o.push_str(&format!("〖{group}〗"));
                } else {
                    o.push_str(&group);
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
                        o.push_str(&marked_fraction(&a, &b));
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
                    // `\left…\right` is a group, as in TeX: an `\over` in it divides only what is inside.
                    "left" if depth + 1 < MAX_NEST => {
                        if !skip_empty_delimiter(t, pos) {
                            o.push_str(&math_arg(t, pos, depth));
                        }
                        o.push_str(&math_seq(t, pos, depth + 1, &MTok::Cmd("right".into())));
                        if is_command(t.get(*pos), "right") {
                            *pos += 1;
                            skip_empty_delimiter(t, pos);
                        }
                    }
                    "left" | "right" | "middle" | "big" | "Big" | "bigg" | "Bigg" | "bigl" | "Bigl" | "biggl" | "Biggl" | "bigr" | "Bigr"
                    | "biggr" | "Biggr" | "bigm" | "Bigm" | "biggm" | "Biggm" => {
                        // Keep the delimiter, drop the sizing.
                        skip_empty_delimiter(t, pos);
                    }
                    "text" | "textrm" | "textit" | "textbf" | "mathrm" | "mathit" | "mathbf" | "mathsf" | "mathtt" | "mathcal" | "mathbb"
                    | "mathfrak" | "boldsymbol" | "bm" | "pmb" | "operatorname" | "mbox" | "hbox" | "emph" | "displaystyle" | "textstyle"
                    | "scriptstyle" => {
                        if t.get(*pos) == Some(&MTok::Open) || !matches!(name, "displaystyle" | "textstyle" | "scriptstyle") {
                            let a = math_arg(t, pos, depth);
                            o.push_str(&a);
                        }
                    }
                    _ if is_style_switch(tok) => skip_spaces(t, pos),
                    "underline" => {
                        let line = format!("▁({})", math_arg(t, pos, depth));
                        // The linear format reads a script after `▁(x)` as underlined too.
                        if script_follows(t, *pos) {
                            skip_spaces(t, pos);
                            o.push_str(&format!("〖{line}〗"));
                        } else {
                            o.push_str(&line);
                        }
                    }
                    "overset" | "stackrel" | "underset" => {
                        let text = math_arg(t, pos, depth);
                        let base = math_arg(t, pos, depth);
                        o.push_str(&with_limit(&base, if name == "underset" { '┬' } else { '┴' }, &text));
                        if script_follows(t, *pos) {
                            skip_spaces(t, pos);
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
                            if depth + 1 < MAX_NEST {
                                o.push_str(&math_seq(t, pos, depth + 1, &MTok::Cmd("end".into())));
                                if is_command(t.get(*pos), "end") {
                                    *pos += 1;
                                    let _ = math_arg(t, pos, depth);
                                }
                            }
                        }
                    }
                    "," | ";" | ":" | "quad" | "qquad" | " " | "enspace" | "thinspace" => o.push(' '),
                    "!" | "limits" | "nolimits" | "nonumber" | "notag" => {}
                    "{" | "}" | "%" | "#" | "&" | "$" | "_" => o.push_str(name),
                    "label" | "tag" => {
                        let _ = math_arg(t, pos, depth);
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

    /// Reads each source as its linear form, and checks that the first save writes `tex` and that
    /// opening and saving that again changes nothing.
    fn check_saves(cases: &[(&str, &str, &str)]) {
        for (src, linear, tex) in cases {
            assert_eq!(latex_to_linear(src), *linear, "{src}");
            assert_eq!(linear_to_latex(linear), *tex, "{src}, saved once");
            assert_eq!(linear_to_latex(&latex_to_linear(tex)), *tex, "{src}, saved twice");
        }
    }

    /// #4076: a font switch acts on the rest of its group and is dropped, like `\mathrm`.
    #[test]
    fn font_switches_are_dropped_and_saves_are_stable() {
        for switch in ["rm", "bf", "it", "sf", "tt", "cal"] {
            for (src, linear) in [("x{\\S d}y", "xdy"), ("{\\S AB}^2", "AB^2"), ("x_\\S B", "x_B"), ("{x\\S}", "x"), ("\\S", "")] {
                let src = src.replace("\\S", &format!("\\{switch}"));
                check_saves(&[(&src, linear, linear)]);
            }
        }
        // A longer name is another command, and stays text.
        assert_eq!(latex_to_linear(r"\rmfamily x"), r"\rmfamily x");
        assert_eq!(linear_to_latex(r"\rm x \over y"), r"\backslash rm x \backslash over y");
        check_saves(&[(r"\emph{if } y", "if y", "if y"), (r"\emph", "", "")]);
    }

    #[test]
    fn text_after_groups_nested_too_deep_is_kept() {
        for levels in [17, 40] {
            let src = format!(r"{}X{}+W", r"\left(A+\frac{".repeat(levels), r"}{2}\right)".repeat(levels));
            let linear = latex_to_linear(&src);
            assert!(linear.ends_with("+W"), "{levels} levels: {linear}");
        }
        assert_eq!(latex_to_linear("a}b"), "ab");
    }

    /// #4076: `a \over b` is a fraction of all its group, and what is beside the group stays out.
    #[test]
    fn over_is_a_fraction_of_its_group_and_saves_are_stable() {
        check_saves(&[
            (r"a \over b", "a/b", "a/b"),
            (r"{a+b \over c+d}x", "(a+b)/(c+d)x", r"\frac{a+b}{c+d}x"),
            (r"{a \over b}x", "(a)/(b)x", r"\frac{a}{b}x"),
            (r"1{2 \over 3}", "1 (2)/(3)", r"1 \frac{2}{3}"),
            (r"{a \over b}{c \over d}", "(a)/(b) (c)/(d)", r"\frac{a}{b} \frac{c}{d}"),
            (r"{a \over b}^2", "〖(a)/(b)〗^2", r"{\frac{a}{b}}^2"),
            (r"{a \over b} _i", "〖(a)/(b)〗_i", r"{\frac{a}{b}}_i"),
            (r"{x+{a \over b}}^2", "〖x+(a)/(b)〗^2", r"{x+\frac{a}{b}}^2"),
            (r"{{a \over b}+x}^2", "〖a/b+x〗^2", "{a/b+x}^2"),
            (r"{{a \over b} \over c}, d", "(a/b)/c, d", "(a/b)/c, d"),
            (r"\frac{{\rm d}y \over 2}{x}", "((dy)/2)/x", "((dy)/2)/x"),
            (r"x^{a \over b}+\sqrt{a \over b}", "x^(a/b)+√(a/b)", r"x^{a/b}+\sqrt{a/b}"),
            // `\left…\right`, a cell and an environment bound it like a group.
            (r"c+\left( a \over b \right)^2", "c+(a/b)^2", "c+(a/b)^2"),
            (r"\left[\left.a \over b\right|+c\right]", "[(a)/(b)|+c]", r"[\frac{a}{b}|+c]"),
            (r"\frac{a}{b}|x|", "(a)/(b)|x|", r"\frac{a}{b}|x|"),
            (r"|\frac{a}{b}|", "|(a)/(b)|", r"|\frac{a}{b}|"),
            (r"(\frac{1}{2},5)", "((1)/(2),5)", r"(\frac{1}{2},5)"),
            (r"x=\frac{1}{2}, y=\frac{1}{3}.", "x=1/2, y=1/3.", "x=1/2, y=1/3."),
            (r"x+ & a \over b \\ y", "x+ (a)/(b) y", r"x+ \frac{a}{b} y"),
            (r"{\begin{matrix} a & b \end{matrix} \over 2}", "(a b)/2", "(a b)/2"),
            // Halves left out, and a second `\over`, which TeX ignores.
            (r"\over", "()/()", r"\frac{}{}"),
            (r"{\over b}", "()/(b)", r"\frac{}{b}"),
            (r"{a \over", "(a)/()", r"\frac{a}{}"),
            (r"{a \over b \over c}", "a/(b c)", "a/(b c)"),
        ]);
        // A save writes `\frac`, so `\frac` keeps to its own halves the same way.
        check_saves(&[(r"\frac{a}{b}x", "(a)/(b)x", r"\frac{a}{b}x"), (r"\frac{a}{b}^2", "〖(a)/(b)〗^2", r"{\frac{a}{b}}^2")]);
    }

    /// What stands after a fraction is no part of its denominator.
    #[test]
    fn a_fraction_ends_before_what_follows_it() {
        let fraction = crate::math::parse_linear("(a)/(b)");
        for after in ["|x|", "‖x‖", ".5", ",5", "x"] {
            for source in [format!(r"\frac{{a}}{{b}}{after}"), format!(r"{{a \over b}}{after}")] {
                let read = crate::math::parse_linear(&latex_to_linear(&source));
                assert!(read.len() > 1 && read[0] == fraction[0], "{source}: {read:?}");
            }
        }
    }

    /// `a/(b)^2` is a over b², and a factor before a fraction is not in it: a save keeps both.
    #[test]
    fn a_saved_fraction_keeps_its_denominator_and_the_factor_before_it() {
        for (linear, tex) in [
            ("(x-y)/(x+y)^2", "(x-y)/(x+y)^2"),
            ("(x)/(y)_i", "(x)/(y)_i"),
            ("n(n+1)/(2n)", r"n \frac{n+1}{2n}"),
            ("x^2(a)/(b)", r"x^2 \frac{a}{b}"),
            ("α(a)/(b)", r"\alpha \frac{a}{b}"),
            ("x┴(a+b)/(c+d)", r"x┴\frac{a+b}{c+d}"),
        ] {
            assert_eq!(linear_to_latex(linear), tex, "{linear}");
            assert_eq!(linear_to_latex(&latex_to_linear(tex)), tex, "{linear}, saved twice");
        }
    }

    /// #4076: lines and text under or over a base read as in the linear format, and are written
    /// back as commands.
    #[test]
    fn lines_and_limits_are_read_and_saves_are_stable() {
        check_saves(&[
            (r"\underline{x}y", "▁(x)y", r"\underline{x}y"),
            (r"\underline{x}^2", "〖▁(x)〗^2", r"{\underline{x}}^2"),
            (r"\underline{x} ^2", "〖▁(x)〗^2", r"{\underline{x}}^2"),
            (r"\overset{a}{x} ^2", "(x)┴(a)^2", r"\overset{a}{x}^2"),
            (r"\underline{a \over b}", "▁(a/b)", r"\underline{a/b}"),
            (r"\stackrel{\rm def}{=}", "=┴(def)", r"\overset{def}{=}"),
            (r"\sin x \stackrel{!}{=} {b \over c}", "sin x =┴(!) (b)/(c)", r"sin x \overset{!}{=} \frac{b}{c}"),
            (r"{a \over b}\stackrel{!}{=}0", "a/b=┴(!)0", r"a/b\overset{!}{=}0"),
            (r"a_{\underline{b}}+a_{\stackrel{!}{=}}", "a_(▁(b))+a_(=┴(!))", r"a_{\underline{b}}+a_{\overset{!}{=}}"),
            (r"\underset{n \to 0}{ab}_i", "(ab)┬(n → 0)_i", r"\underset{n \to 0}{ab}_i"),
            (r"\underset{x}{\max} f", "max┬(x) f", r"\underset{x}{max} f"),
            (r"\underset{b}{\overset{a}{x}}", "((x)┴(a))┬(b)", r"\underset{b}{\overset{a}{x}}"),
            (r"\underline", "▁()", r"\underline{}"),
            (r"\overset{a}", "()┴(a)", r"\overset{a}{}"),
            (r"\stackrel", "()┴()", r"\overset{}{}"),
        ]);
        // An equation made in an app has these forms too.
        for (linear, tex) in [
            ("lim┬(n→∞) a_n", r"\underset{n\to\infty}{lim} a_n"),
            ("limsup┬(n) x→┴(f) y", r"\underset{n}{limsup} x\overset{f}{\to} y"),
            ("〖x^2〗┴(α)", r"\overset{\alpha}{x^2}"),
        ] {
            assert_eq!(linear_to_latex(linear), tex, "{linear}");
        }
        assert!(MATH_FUNCTIONS.iter().all(|name| name.len() <= MAX_FUNCTION_NAME));
        // Forms that LaTeX is not read as stay text, as does what a script would change or belong to.
        for linear in
            ["10┴x", "10┴(x)", "x┴2.5", "x┴-1", "x=┴def y", "lim┬n", "maximal┬(x)", "▁2.5", "▁x^2", "▁(x)^2", "▁(x)_i", "a_▁(b)", "a^=┴(b)", "┴(x)"]
        {
            assert_eq!(linear_to_latex(linear), linear);
            assert_eq!(latex_to_linear(linear), linear);
        }
        assert_eq!(linear_to_latex("▁√(x)"), r"▁\sqrt{x}");
        // What a limit holds is written as strictly as the rest.
        let tex = linear_to_latex("(\\input x)┴(\\write y)▁(\\def)a\\overset b");
        assert_eq!(tex, r"\overset{\backslash write y}{\backslash input x}\underline{\backslash def}a\backslash overset b");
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
        let nest = |open: &str, inner: &str, close: &str| format!("{}{inner}{}", open.repeat(8_000), close.repeat(8_000));
        for linear in [
            "(".repeat(8_000) + "x" + &")".repeat(8_000) + "┴(a)",
            "x┴(a)".repeat(8_000),
            "▁(".repeat(8_000),
            "x┬".repeat(8_000),
            nest("(", "x", ")/(y)^2"),
            nest("(", "x", ")┴"),
            nest("x┴(", "x", ")"),
            nest("▁(", "x", ")^2"),
        ] {
            let (read, size) = (reads(&linear), linear.chars().count());
            assert!(read <= size * 4, "{read} characters read for {size}");
        }
        // Reading LaTeX: many `\over`, in one group, side by side and nested past the limit.
        for (shape, src) in [
            "a\\over ".repeat(8_000),
            "{a\\over b}".repeat(8_000),
            "{a\\over b}^2".repeat(8_000),
            "{a\\over ".repeat(8_000),
            nest("{", "a", "\\over b}"),
            nest("\\frac{", "a", "}{b}"),
            "\\left(a\\over ".repeat(8_000),
            "\\begin{x}a\\over ".repeat(8_000),
            "\\stackrel{\\rm ".repeat(8_000),
            "\\underline{".repeat(8_000),
        ]
        .into_iter()
        .enumerate()
        {
            LINEAR_READS.with(|reads| reads.set(0));
            let linear = latex_to_linear(&src);
            let (read, size) = (LINEAR_READS.with(std::cell::Cell::get), src.chars().count());
            // Each nesting level kept copies its text once more.
            assert!(read <= size * (MAX_NEST + 2) && linear.chars().count() <= size * 4, "shape {shape}: {read} characters read for {size}");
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
