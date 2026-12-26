//! LaTeX math and the linear format converted as text, keeping the source's spacing: for LaTeX
//! documents, whose math should read back as it was written. [`crate::math_latex`] converts the
//! same two syntaxes through the equation tree.

use crate::math::{MScr, math_alnum};
use crate::math_linear::is_combining;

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

/// Math alphabets a LaTeX command selects, with the alphabet and boldness `math_alnum` takes.
const MATH_ALPHABETS: &[(&str, MScr, bool)] = &[
    ("mathbb", MScr::DoubleStruck, false),
    ("mathcal", MScr::Script, false),
    ("mathfrak", MScr::Fraktur, false),
    ("mathbf", MScr::Roman, true),
    ("mathsf", MScr::SansSerif, false),
];

fn math_alphabet(name: &str) -> Option<(MScr, bool)> {
    MATH_ALPHABETS.iter().find(|(n, _, _)| *n == name).map(|(_, scr, bold)| (*scr, *bold))
}

/// Export-only alphabets. `\mathtt` and `\mathit` keep only their argument on import, so they stay
/// out of `MATH_ALPHABETS`; monospace and italic characters still need a command on export.
/// The bold script, Fraktur and sans-serif letters have no pdfLaTeX command of their own, so they
/// export as the plain alphabet (the bold is lost, but the file stays ASCII).
const EXPORT_ALPHABETS: &[(&str, MScr, bool)] = &[
    ("mathtt", MScr::Monospace, false),
    ("mathit", MScr::Roman, false),
    ("mathcal", MScr::Script, true),
    ("mathfrak", MScr::Fraktur, true),
    ("mathsf", MScr::SansSerif, true),
];

/// The tokens with each alphabet command's argument in the alphabet's own characters and the command
/// gone (`\mathbb{N}` is `{ℕ}`). Set here, before the conversion, so the names it writes itself (`sin`
/// for `\sin`) stay the plain words the parser knows. The innermost alphabet wins.
fn set_alphabets(toks: Vec<MTok>) -> Vec<MTok> {
    let mut out = Vec::with_capacity(toks.len());
    // The alphabet around each open group, the one in force, and the one a command gives its argument.
    let (mut outer, mut current, mut next) = (Vec::new(), None, None);
    for tok in toks {
        match tok {
            MTok::Cmd(name) => {
                next = math_alphabet(&name);
                if next.is_none() {
                    out.push(MTok::Cmd(name));
                }
            }
            MTok::Char(' ') if next.is_some() => {}
            // A character alone after the command is an argument too, apart from a digit before it.
            MTok::Char(c) if c.is_ascii_alphanumeric() => match (next.take(), current) {
                (Some((scr, bold)), _) => out.extend([MTok::Open, MTok::Char(math_alnum(c, bold, false, scr)), MTok::Close]),
                (None, Some((scr, bold))) => out.push(MTok::Char(math_alnum(c, bold, false, scr))),
                (None, None) => out.push(MTok::Char(c)),
            },
            MTok::Char(c) => {
                next = None;
                out.push(MTok::Char(c));
            }
            MTok::Open => {
                outer.push(current);
                current = next.take().or(current);
                out.push(MTok::Open);
            }
            MTok::Close => {
                next = None;
                current = outer.pop().flatten();
                out.push(MTok::Close);
            }
            MTok::OptOpen | MTok::OptClose => {
                next = None;
                out.push(tok);
            }
        }
    }
    out
}

/// Brackets a number of several characters set in an alphabet that `o` ends with, looking back no
/// further than `from`. The parser reads a number only in ASCII digits, so a script or an accent
/// written after `𝟏𝟐` would go on `𝟐` alone; after `〖𝟏𝟐〗` it goes on the number.
fn group_number(o: &mut String, from: usize) {
    // The digits of the five alphabets that have them follow each other, ten by ten.
    let alphabet = |c: char| matches!(c, '\u{1D7CE}'..='\u{1D7FF}').then(|| (c as u32 - 0x1D7CE) / 10);
    let Some(last) = o.chars().next_back().and_then(alphabet) else { return };
    let (mut start, mut after_digit) = (o.len(), false);
    // The linear parser's rule for a number: `12`, `1.5`, `.5`, `1,000`.
    for (k, c) in o.get(from..).unwrap_or_default().char_indices().rev() {
        let digit = alphabet(c) == Some(last);
        if !digit && !(after_digit && matches!(c, '.' | ',')) {
            break;
        }
        if c != ',' {
            start = from + k;
        }
        after_digit = digit;
    }
    if o.get(start..).is_some_and(|number| number.chars().nth(1).is_some()) {
        o.insert(start, '〖');
        o.push('〗');
    }
}

/// The command and plain letter or digit of a math alphanumeric (`ℕ` is `\mathbb` and `N`), so
/// the export names the alphabet rather than writing a character pdfLaTeX cannot typeset. A slanted
/// bold or sans-serif letter exports as the upright one, which has a command.
fn math_alphabet_of(c: char) -> Option<(&'static str, char)> {
    if !matches!(c, '\u{2100}'..='\u{214F}' | '\u{1D400}'..='\u{1D7FF}') {
        return None;
    }
    MATH_ALPHABETS.iter().chain(EXPORT_ALPHABETS).find_map(|(name, scr, bold)| {
        ('A'..='Z')
            .chain('a'..='z')
            .chain('0'..='9')
            .find(|p| [false, true].iter().any(|italic| math_alnum(*p, *bold, *italic, *scr) == c))
            .map(|p| (*name, p))
    })
}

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
                    None => {
                        i += 1;
                        // A command with its argument is one operand only in braces.
                        if let Some((name, plain)) = chars.get(i).copied().and_then(math_alphabet_of) {
                            o.push_str(&format!("{{\\{name}{{{plain}}}}}"));
                            i += 1;
                        }
                    }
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
            c if math_alphabet_of(c).is_some() => {
                if let Some((name, plain)) = math_alphabet_of(c) {
                    o.push_str(&format!("\\{name}{{{plain}}}"));
                }
            }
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
    let toks = set_alphabets(math_tokens(src));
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

/// The argument of an accent, which goes on the whole of a number.
fn accent_base(t: &[MTok], pos: &mut usize, depth: usize) -> String {
    let mut a = math_arg(t, pos, depth);
    group_number(&mut a, 0);
    a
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

fn math_seq(t: &[MTok], pos: &mut usize, depth: usize, in_opt: bool) -> String {
    let mut o = String::new();
    // Where the last group, or what follows the last script, starts: `{0},{1}^2` squares only the 1.
    let mut base = 0;
    while let Some(tok) = t.get(*pos) {
        match tok {
            MTok::Close => break,
            MTok::OptClose if in_opt => break,
            MTok::Open => {
                *pos += 1;
                base = o.len();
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
                group_number(&mut o, base);
                o.push(c);
                o.push_str(&wrap_part(&a));
                base = o.len();
                continue;
            }
            MTok::Char('&') => o.push(' '),
            MTok::Char('~') => o.push(' '),
            MTok::Char(c) => {
                if is_combining(*c) {
                    group_number(&mut o, base);
                }
                o.push(*c);
            }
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
                    "text" | "textrm" | "textit" | "textbf" | "mathrm" | "mathit" | "mathtt" | "boldsymbol" | "bm" | "pmb" | "operatorname"
                    | "mbox" | "hbox" | "displaystyle" | "textstyle" | "scriptstyle" => {
                        if t.get(*pos) == Some(&MTok::Open) || !matches!(name, "displaystyle" | "textstyle" | "scriptstyle") {
                            let a = math_arg(t, pos, depth);
                            o.push_str(&a);
                        }
                    }
                    "overline" | "bar" => o.push_str(&format!("{}¯", wrap_part(&math_arg(t, pos, depth)))),
                    "hat" | "widehat" => o.push_str(&format!("{}̂", accent_base(t, pos, depth))),
                    "tilde" | "widetilde" => o.push_str(&format!("{}̃", accent_base(t, pos, depth))),
                    "vec" => o.push_str(&format!("{}⃗", accent_base(t, pos, depth))),
                    "dot" => o.push_str(&format!("{}̇", accent_base(t, pos, depth))),
                    "ddot" => o.push_str(&format!("{}̈", accent_base(t, pos, depth))),
                    "acute" => o.push_str(&format!("{}́", accent_base(t, pos, depth))),
                    "grave" => o.push_str(&format!("{}̀", accent_base(t, pos, depth))),
                    "breve" => o.push_str(&format!("{}̆", accent_base(t, pos, depth))),
                    "check" => o.push_str(&format!("{}̌", accent_base(t, pos, depth))),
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

    /// `\mathbb{N}` and its kin keep their alphabet: ℕ is not N. The export names the alphabet again.
    #[test]
    fn math_alphabets_survive_both_ways() {
        for (tex, linear) in [
            (r"\mathbb{N}", "ℕ"),
            (r"\mathbb{Z}", "ℤ"),
            (r"\mathcal{U}", "𝒰"),
            (r"\mathfrak{g}", "𝔤"),
            (r"\mathbf{1}", "𝟏"),
            (r"\mathsf{ap}_f(p)", "𝖺𝗉_f(p)"),
            (r"\mathbb{N}\to\mathbb{R}", "ℕ→ℝ"),
        ] {
            assert_eq!(latex_to_linear(tex), linear, "{tex}");
        }
        for (linear, tex) in
            [("ℕ", r"\mathbb{N}"), ("𝒰", r"\mathcal{U}"), ("𝟏", r"\mathbf{1}"), ("𝖺𝗉", r"\mathsf{a}\mathsf{p}"), ("∈ℕ", r"\in\mathbb{N}")]
        {
            assert_eq!(linear_to_latex(linear), tex, "{linear}");
        }
        // Monospace characters (from an equation's runs) export as `\mathtt`, never as raw Unicode.
        assert_eq!(linear_to_latex("𝚡"), r"\mathtt{x}");
        // Bold script, Fraktur and sans-serif letters (from runs) export as ASCII commands too.
        assert_eq!(linear_to_latex("𝓐"), r"\mathcal{A}");
        assert_eq!(linear_to_latex("𝕬"), r"\mathfrak{A}");
        assert_eq!(linear_to_latex("𝗮"), r"\mathsf{a}");
        // An outer alphabet keeps a multi-digit exponent whole.
        let linear = latex_to_linear(r"\mathbf{x^{12}}");
        assert_eq!(linear, "𝐱^(𝟏𝟐)");
        assert_eq!(latex_to_linear(r"x^{\mathbf{12}}"), "x^(𝟏𝟐)");
        // So does a number that is a script's base; a single digit or a number without a script stays bare.
        for (tex, linear, base) in
            [(r"\mathbf{12^3}", "〖𝟏𝟐〗^𝟑", 2), (r"\mathbf{a+1.5_{12}}", "𝐚+〖𝟏.𝟓〗_(𝟏𝟐)", 3), (r"\mathbf{2^3+12}", "𝟐^𝟑+𝟏𝟐", 1)]
        {
            assert_eq!(latex_to_linear(tex), linear, "{tex}");
            let nodes = crate::math::parse_linear(linear);
            let read =
                nodes.iter().find_map(|n| if let crate::math::MNode::Script { base, .. } = n { Some(crate::math::to_linear(base)) } else { None });
            assert_eq!(read.map(|b| b.chars().count()), Some(base), "{tex}: the whole base");
        }
        // A Greek letter in an alphabet command stays the letter, and exports as its command.
        assert_eq!(linear_to_latex(&latex_to_linear(r"\mathbf{\alpha}")), r"\alpha");
        // Empty argument, and plain `\text` still keeps the letters as they are.
        assert_eq!(latex_to_linear(r"\mathbb{}x"), "x");
        assert_eq!(latex_to_linear(r"\text{N}"), "N");
    }

    /// The import of `tex` is `linear`, and saving and opening that again changes nothing.
    fn reopens_as(tex: &str, linear: &str) {
        assert_eq!(latex_to_linear(tex), linear, "{tex}");
        let saved = linear_to_latex(linear);
        assert_eq!(latex_to_linear(&saved), linear, "{tex}, saved as {saved}");
    }

    /// The export braces an alphabet command that is a script: `x^\mathbf{2}` read back as `x^()2`.
    #[test]
    fn a_script_in_an_alphabet_is_exported_in_braces() {
        assert_eq!(linear_to_latex("x^𝟐"), r"x^{\mathbf{2}}");
        assert_eq!(linear_to_latex("x_ℕ^𝒰+1"), r"x_{\mathbb{N}}^{\mathcal{U}}+1");
        // Only the operand, and only a command: plain and parenthesised scripts and a bare `^` stay.
        assert_eq!(linear_to_latex("x^𝟐𝐲"), r"x^{\mathbf{2}}\mathbf{y}");
        assert_eq!(linear_to_latex("x^2+x^(𝟐)+x^"), r"x^2+x^{\mathbf{2}}+x^");
        for (tex, linear) in [
            (r"x^{\mathbf{2}}", "x^𝟐"),
            (r"x_{\mathbf{2}}", "x_𝟐"),
            (r"x_{\mathbb{N}}^{\mathfrak{g}}", "x_ℕ^𝔤"),
            (r"x^{\mathsf{ab}}", "x^(𝖺𝖻)"),
            // LaTeX takes the command and its argument without braces too.
            (r"x^\mathbf{2}+y_\mathbf z", "x^𝟐+y_𝐳"),
        ] {
            reopens_as(tex, linear);
        }
    }

    /// Italic characters pdfLaTeX cannot typeset export as commands; the slant of a bold or
    /// sans-serif letter is lost. `\mathit` still keeps only its argument on import.
    #[test]
    fn italic_letters_are_exported_as_commands() {
        for (linear, tex) in [
            ("𝑥", r"\mathit{x}"),
            ("𝐴𝑧", r"\mathit{A}\mathit{z}"),
            ("ℎ", r"\mathit{h}"),
            ("y^𝑛", r"y^{\mathit{n}}"),
            ("𝒙", r"\mathbf{x}"),
            ("𝘢", r"\mathsf{a}"),
            ("𝙖", r"\mathsf{a}"),
            ("xh1ℏ", r"xh1\hbar"),
        ] {
            assert_eq!(linear_to_latex(linear), tex, "{linear}");
        }
        assert_eq!(latex_to_linear(r"\mathit{x}"), "x");
    }

    /// An alphabet leaves the names of functions and unknown commands alone: `𝐬𝐢𝐧` is three letters
    /// to the parser. Letters the source writes (`\mathsf{min}`) are set in the alphabet.
    #[test]
    fn an_alphabet_keeps_function_names() {
        use crate::math::{MNode, parse_linear, to_linear};
        for (tex, linear) in [
            (r"\mathbf{\sin^2 x}", "sin ^𝟐 𝐱"),
            (r"\mathbf{\sin}", "sin"),
            (r"\mathbf{\frac{\sin x}{2}}", "(sin 𝐱)/𝟐"),
            (r"\mathbf{\unknowncmd x}", r"\unknowncmd 𝐱"),
            (r"\mathsf{min}", "𝗆𝗂𝗇"),
        ] {
            assert_eq!(latex_to_linear(tex), linear, "{tex}");
        }
        let nodes = parse_linear(&latex_to_linear(r"\mathbf{\sin^2 x}"));
        let Some(MNode::Script { base, .. }) = nodes.first() else { panic!("not a script: {nodes:?}") };
        assert_eq!(to_linear(base), "sin");
        // The innermost alphabet wins, and the outer one is back after it.
        assert_eq!(latex_to_linear(r"\mathbf{a\mathsf{b}c}d"), "𝐚𝖻𝐜d");
        assert_eq!(latex_to_linear(r"\mathbf {a} \mathbf b \mathbf"), "𝐚 𝐛");
    }

    /// A number in an alphabet is one base for a script or an accent written after it, whichever of
    /// the two commands is outside, and stays one when the file is saved and opened again.
    #[test]
    fn a_number_in_an_alphabet_is_one_base() {
        use crate::math::{MNode, parse_linear, to_linear};
        for (tex, linear, base) in [
            (r"\mathbf{12}^3", "〖𝟏𝟐〗^3", "𝟏𝟐"),
            (r"\mathbf{12}_{3}", "〖𝟏𝟐〗_3", "𝟏𝟐"),
            (r"\mathbf{12^3}", "〖𝟏𝟐〗^𝟑", "𝟏𝟐"),
            (r"\mathbf{1,000.5}^3", "〖𝟏,𝟎𝟎𝟎.𝟓〗^3", "𝟏,𝟎𝟎𝟎.𝟓"),
            (r"a+\mathbf{.5}^3", "a+〖.𝟓〗^3", ".𝟓"),
            (r"\text{\mathsf{12}}^3", "〖𝟣𝟤〗^3", "𝟣𝟤"),
            (r"\mathbf{x12}^3", "𝐱〖𝟏𝟐〗^3", "𝟏𝟐"),
            (r"\mathbf{\hat{12}}", "〖𝟏𝟐〗\u{302}", "𝟏𝟐"),
            (r"\hat{\mathbf{12}}", "〖𝟏𝟐〗\u{302}", "𝟏𝟐"),
            (r"\mathbb{\vec{12}}", "〖𝟙𝟚〗\u{20D7}", "𝟙𝟚"),
            (r"\vec{\mathbb{12}}", "〖𝟙𝟚〗\u{20D7}", "𝟙𝟚"),
            // One digit needs no brackets, nor does a digit that only stands beside the base.
            (r"\mathbf{2}^3", "𝟐^3", "𝟐"),
            (r"\hat{\mathbf{2}}", "𝟐\u{302}", "𝟐"),
            (r"\mathbf{\hat{2}}", "𝟐\u{302}", "𝟐"),
            (r"\mathbf{1}\mathbf{2}^3", "𝟏𝟐^3", "𝟐"),
            (r"\mathbf1\mathbf2^3", "𝟏𝟐^3", "𝟐"),
            (r"\mathbf{0},\mathbf{1}^3", "𝟎,𝟏^3", "𝟏"),
            (r"\mathbf{1}\mathsf{2}^3", "𝟏𝟤^3", "𝟤"),
            (r"12^3", "12^3", "12"),
        ] {
            reopens_as(tex, linear);
            let nodes = parse_linear(linear);
            let read = nodes.iter().find_map(|n| match n {
                MNode::Script { base, .. } | MNode::Acc { e: base, .. } => Some(to_linear(base)),
                _ => None,
            });
            assert_eq!(read.as_deref(), Some(base), "{tex}");
        }
        // The digits of a script before it are not part of the base, and without a script or an accent
        // nothing is bracketed.
        assert_eq!(latex_to_linear(r"\mathbf{x^{1}2^3}"), "𝐱^𝟏𝟐^𝟑");
        assert_eq!(latex_to_linear(r"x^{\mathbf{12}}_{\mathbf{34}}"), "x^(𝟏𝟐)_(𝟑𝟒)");
        assert_eq!(latex_to_linear(r"\mathbf{12}+\hat{}\mathbf{}^3"), "𝟏𝟐+\u{302}^3");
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
