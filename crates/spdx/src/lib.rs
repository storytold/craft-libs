//! SPDX licence expressions, such as `(MIT OR Apache-2.0) AND Unicode-3.0`, read into a tree.
//!
//! [`parse`] reads `AND`, `OR` and `WITH` (upper or lower case), parentheses, the deprecated `/` for
//! `OR`, a trailing `+`, `LicenseRef-*` and `DocumentRef-*:LicenseRef-*`. Anything else is an error
//! that says why. It checks the shape of an identifier, not whether it is on the SPDX licence list,
//! and keeps it as written. Which licences are acceptable, and which option of an `OR` is taken, is
//! the caller's policy.
//!
//! ```
//! use craft_spdx::{Expr, parse};
//!
//! let Ok(Expr::Or(options)) = parse("MIT OR Apache-2.0 WITH LLVM-exception") else { panic!("a choice") };
//! assert_eq!(options.len(), 2);
//! assert!(parse("MIT OR").is_err());
//! ```

#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

use std::fmt;

/// Deepest parenthesis nesting the parser follows (real expressions use one or two levels).
const MAX_DEPTH: usize = 32;

/// Why an expression can't be read, as a clause to put after the expression's name.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct ParseError(String);

/// One licence of an expression: an identifier (`+` kept) and its `WITH` exception.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Term {
    pub id: String,
    pub exception: Option<String>,
}

impl fmt::Display for Term {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.exception {
            Some(e) => write!(f, "{} WITH {e}", self.id),
            None => f.write_str(&self.id),
        }
    }
}

/// A parsed SPDX expression.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Expr {
    Licence(Term),
    /// Every part applies.
    And(Vec<Expr>),
    /// One option is chosen.
    Or(Vec<Expr>),
}

impl Expr {
    /// Whether there is a choice to make anywhere in the expression.
    pub fn has_or(&self) -> bool {
        match self {
            Expr::Licence(_) => false,
            Expr::And(parts) => parts.iter().any(Expr::has_or),
            Expr::Or(_) => true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Tok {
    Open,
    Close,
    And,
    Or,
    With,
    Id(String),
}

/// An SPDX expression as a tree (`WITH` binds tightest, then `AND`, then `OR`), or why it can't be
/// read.
///
/// A list of one is never made: `((MIT))` is a [`Expr::Licence`].
pub fn parse(expr: &str) -> Result<Expr, ParseError> {
    let mut p = Parser { toks: tokens(expr)?, pos: 0 };
    if p.toks.is_empty() {
        return Err(ParseError("it is empty".into()));
    }
    let tree = p.or_expr(0)?;
    if let Some(t) = p.toks.get(p.pos) {
        return Err(ParseError(format!("unexpected {} after a complete expression", describe(t))));
    }
    Ok(tree)
}

fn tokens(expr: &str) -> Result<Vec<Tok>, ParseError> {
    let mut out = Vec::new();
    let mut word = String::new();
    for c in expr.chars() {
        match c {
            '(' | ')' | '/' => {
                flush(&mut word, &mut out)?;
                out.push(match c {
                    '(' => Tok::Open,
                    ')' => Tok::Close,
                    // The deprecated `MIT/Apache-2.0` form means `MIT OR Apache-2.0`.
                    _ => Tok::Or,
                });
            }
            c if c.is_whitespace() => flush(&mut word, &mut out)?,
            c if c.is_ascii_alphanumeric() || matches!(c, '-' | '.' | '+' | ':') => word.push(c),
            other => return Err(ParseError(format!("unexpected character `{other}`"))),
        }
    }
    flush(&mut word, &mut out)?;
    Ok(out)
}

fn flush(word: &mut String, out: &mut Vec<Tok>) -> Result<(), ParseError> {
    if word.is_empty() {
        return Ok(());
    }
    let w = std::mem::take(word);
    out.push(match w.as_str() {
        "AND" | "and" => Tok::And,
        "OR" | "or" => Tok::Or,
        "WITH" | "with" => Tok::With,
        _ => {
            check_id(&w)?;
            Tok::Id(w)
        }
    });
    Ok(())
}

/// An identifier: `+` only at the end; `DocumentRef-…` only as `DocumentRef-…:LicenseRef-…`, the only
/// form with a `:`; an id after each `DocumentRef-` and `LicenseRef-`. The prefixes match in any case,
/// as the allowlist does.
fn check_id(w: &str) -> Result<(), ParseError> {
    let body = w.strip_suffix('+').unwrap_or(w);
    let has = |s: &str, prefix: &str| s.get(..prefix.len()).is_some_and(|p| p.eq_ignore_ascii_case(prefix));
    let named = |s: &str, prefix: &str| has(s, prefix) && s.len() > prefix.len();
    let bad_plus = body.is_empty() || body.contains('+');
    let bad_ref = match body.split_once(':') {
        Some((doc, lic)) => !named(doc, "DocumentRef-") || !named(lic, "LicenseRef-") || lic.contains(':'),
        None => body.eq_ignore_ascii_case("LicenseRef-") || has(body, "DocumentRef-"),
    };
    if bad_plus || bad_ref { Err(ParseError(format!("`{w}` is not an SPDX identifier"))) } else { Ok(()) }
}

fn describe(t: &Tok) -> String {
    match t {
        Tok::Open => "`(`".into(),
        Tok::Close => "`)`".into(),
        Tok::And => "`AND`".into(),
        Tok::Or => "`OR`".into(),
        Tok::With => "`WITH`".into(),
        Tok::Id(s) => format!("`{s}`"),
    }
}

struct Parser {
    toks: Vec<Tok>,
    pos: usize,
}

/// One node for a single part, `make` for several.
fn join(mut parts: Vec<Expr>, make: fn(Vec<Expr>) -> Expr) -> Expr {
    if parts.len() == 1 { parts.remove(0) } else { make(parts) }
}

impl Parser {
    fn next(&mut self) -> Option<Tok> {
        let t = self.toks.get(self.pos).cloned();
        if t.is_some() {
            self.pos += 1;
        }
        t
    }

    fn eat(&mut self, want: &Tok) -> bool {
        if self.toks.get(self.pos) == Some(want) {
            self.pos += 1;
            true
        } else {
            false
        }
    }

    fn or_expr(&mut self, depth: usize) -> Result<Expr, ParseError> {
        let mut options = vec![self.and_expr(depth)?];
        while self.eat(&Tok::Or) {
            options.push(self.and_expr(depth)?);
        }
        Ok(join(options, Expr::Or))
    }

    fn and_expr(&mut self, depth: usize) -> Result<Expr, ParseError> {
        let mut parts = vec![self.term(depth)?];
        while self.eat(&Tok::And) {
            parts.push(self.term(depth)?);
        }
        Ok(join(parts, Expr::And))
    }

    fn term(&mut self, depth: usize) -> Result<Expr, ParseError> {
        match self.next() {
            Some(Tok::Open) => {
                if depth >= MAX_DEPTH {
                    return Err(ParseError(format!("parentheses nest deeper than {MAX_DEPTH}")));
                }
                let inner = self.or_expr(depth + 1)?;
                if self.eat(&Tok::Close) { Ok(inner) } else { Err(ParseError("a `(` is not closed".into())) }
            }
            Some(Tok::Id(id)) => {
                let exception = if self.eat(&Tok::With) {
                    match self.next() {
                        Some(Tok::Id(e)) => Some(e),
                        _ => return Err(ParseError(format!("`{id} WITH` needs an exception identifier"))),
                    }
                } else {
                    None
                };
                Ok(Expr::Licence(Term { id, exception }))
            }
            Some(t) => Err(ParseError(format!("expected a licence, found {}", describe(&t)))),
            None => Err(ParseError("it ends where a licence is expected".into())),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every licence of the expression, in order.
    fn ids(expr: &str) -> Vec<String> {
        fn walk(e: &Expr, out: &mut Vec<String>) {
            match e {
                Expr::Licence(t) => out.push(t.to_string()),
                Expr::And(v) | Expr::Or(v) => v.iter().for_each(|x| walk(x, out)),
            }
        }
        let mut out = Vec::new();
        if let Ok(e) = parse(expr) {
            walk(&e, &mut out);
        }
        out
    }

    fn lic(id: &str) -> Expr {
        Expr::Licence(Term { id: id.into(), exception: None })
    }

    #[test]
    fn a_broken_expression_is_an_error() {
        for e in [
            "",
            "MIT OR",
            "(MIT",
            "MIT)",
            "MIT Apache-2.0",
            "OR MIT",
            "MIT WITH",
            "MIT WITH (x)",
            "MIT, Apache-2.0",
            "+MIT",
            "MI+T",
            "A:LicenseRef-x",
            // A reference with no id, or a document reference without its licence.
            "MIT OR DocumentRef-:LicenseRef-x",
            "MIT OR DocumentRef-a:LicenseRef-",
            "MIT OR LicenseRef-",
            "MIT OR DocumentRef-a",
            "MIT OR LicenseRef-+",
            "MIT OR licenseref-",
            "MIT OR documentref-a",
            "MIT OR DocumentRef-a:LicenseRef-x:y",
            // A complete first option doesn't excuse a broken rest.
            "MIT OR (Apache-2.0",
            "MIT OR Apache-2.0 GPL-3.0-only",
        ] {
            assert!(parse(e).is_err(), "{e}");
        }
        let deep = format!("{}MIT{}", "(".repeat(MAX_DEPTH + 1), ")".repeat(MAX_DEPTH + 1));
        assert!(parse(&deep).is_err());
        let ok = format!("{}MIT{}", "(".repeat(MAX_DEPTH), ")".repeat(MAX_DEPTH));
        assert_eq!(parse(&ok), Ok(lic("MIT")));
    }

    #[test]
    fn the_parser_names_every_licence_and_exception() {
        assert_eq!(ids("(Apache-2.0 OR MIT) AND BSD-3-Clause"), vec!["Apache-2.0", "MIT", "BSD-3-Clause"]);
        assert_eq!(ids("Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT"), vec!["Apache-2.0 WITH LLVM-exception", "Apache-2.0", "MIT"]);
        assert_eq!(ids("BSD-3-Clause/MIT"), vec!["BSD-3-Clause", "MIT"]);
        assert_eq!(ids("GPL-2.0+ with Classpath-exception-2.0"), vec!["GPL-2.0+ WITH Classpath-exception-2.0"]);
        assert_eq!(ids("DocumentRef-a:LicenseRef-b"), vec!["DocumentRef-a:LicenseRef-b"]);
        assert_eq!(ids("documentref-a:licenseref-b"), vec!["documentref-a:licenseref-b"]);
        // `AND` binds tighter than `OR`; parentheses group; one licence is a leaf, not a list of one.
        assert_eq!(parse("A OR B AND C"), Ok(Expr::Or(vec![lic("A"), Expr::And(vec![lic("B"), lic("C")])])));
        assert_eq!(parse("(A OR B) AND C"), Ok(Expr::And(vec![Expr::Or(vec![lic("A"), lic("B")]), lic("C")])));
        assert_eq!(parse("A AND B OR C"), Ok(Expr::Or(vec![Expr::And(vec![lic("A"), lic("B")]), lic("C")])));
        assert_eq!(parse("A OR B OR C"), Ok(Expr::Or(vec![lic("A"), lic("B"), lic("C")])));
        assert_eq!(parse("((A))"), Ok(lic("A")));
        // Expressions crates declare (mixed `/`, `AND`, `OR`).
        for e in [
            "(MIT OR Apache-2.0) AND OFL-1.1 AND Ubuntu-font-1.0",
            "(MIT OR Apache-2.0) AND IJG",
            "CC0-1.0 OR MIT-0 OR Apache-2.0",
            "Zlib OR Apache-2.0 OR MIT",
            "Unlicense/MIT",
        ] {
            let read = parse(e);
            assert!(read.is_ok(), "{e}: {read:?}");
        }
    }
}
