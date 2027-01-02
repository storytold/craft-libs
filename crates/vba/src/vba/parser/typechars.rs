//! Declaration characters bind names statically; they never coerce a use-site value.
use super::{PResult, Parser};
use crate::vba::{
    ast::{Arg, Expr, Line, ModuleAst, ProcKind, Stmt, VarDecl},
    lexer::{Tok, Token},
};
use std::collections::{BTreeMap, BTreeSet};
pub(super) fn suffix(c: char) -> Option<&'static str> {
    Some(match c {
        '%' => "Integer",
        '&' => "Long",
        '^' => "LongLong",
        '!' => "Single",
        '#' => "Double",
        '@' => "Currency",
        '$' => "String",
        _ => return None,
    })
}
fn normalize(t: &str) -> String {
    let t = t.to_ascii_lowercase();
    if t == "longptr" { if usize::BITS == 64 { "longlong".into() } else { "long".into() } } else { t }
}
impl Parser {
    pub(super) fn decl_type(&mut self, name: &str, suf: Option<char>, explicit: Option<String>, defaults: bool) -> PResult<Option<String>> {
        let typed = suf.and_then(suffix).map(str::to_owned);
        if let (Some(a), Some(b)) = (&typed, &explicit)
            && normalize(a) != normalize(b)
        {
            return self.err("Type declaration character does not match declared data type");
        }
        let ty = explicit.or(typed).or_else(|| {
            if defaults && !self.scope.starts_with('\0') {
                name.chars().next().and_then(|c| self.defaults.get(&c.to_ascii_lowercase()).or_else(|| self.defaults.get(&'*')).cloned())
            } else {
                None
            }
        });
        self.declarations.insert((self.scope.clone(), name.to_ascii_lowercase()), ty.clone().unwrap_or_else(|| "Variant".into()));
        Ok(ty)
    }
    pub(super) fn def_type(&mut self) -> PResult<bool> {
        let Some(Tok::Ident(name)) = self.peek() else { return Ok(false) };
        let ty = match name.to_ascii_lowercase().as_str() {
            "defint" => "Integer",
            "deflng" => "Long",
            "deflnglng" => "LongLong",
            "deflngptr" => "LongPtr",
            "defsng" => "Single",
            "defdbl" => "Double",
            "defcur" => "Currency",
            "defstr" => "String",
            "defbool" => "Boolean",
            "defbyte" => "Byte",
            "defdate" => "Date",
            "defobj" => "Object",
            "defvar" => "Variant",
            _ => return Ok(false),
        };
        self.bump();
        loop {
            let from = self.ident()?.to_ascii_lowercase();
            let to = if self.eat(&Tok::Op("-")) { self.ident()?.to_ascii_lowercase() } else { from.clone() };
            let letter = |s: &str| s.as_bytes().first().copied().filter(|_| s.len() == 1).filter(u8::is_ascii_lowercase);
            let (a, b) = match (letter(&from), letter(&to)) {
                (Some(a), Some(b)) if a <= b => (a, b),
                _ => return self.err("DefType requires an ascending A-Z letter range"),
            };
            if (a..=b).any(|c| self.defaults.contains_key(&(c as char))) {
                return self.err("A Deftype letter range cannot be redefined");
            }
            for c in a..=b {
                self.defaults.insert(c as char, ty.into());
            }
            if a == b'a' && b == b'z' {
                self.defaults.insert('*', ty.into());
            }
            if !self.eat(&Tok::Comma) {
                break;
            }
        }
        self.end_stmt()?;
        Ok(true)
    }
    pub(super) fn integer_literal(&self, n: f64, integer: bool, suf: Option<char>) -> PResult<Expr> {
        let ty = match suf {
            Some('%') => Some(("Integer", i16::MIN as f64, i16::MAX as f64)),
            Some('&') => Some(("Long", i32::MIN as f64, i32::MAX as f64)),
            _ => None,
        };
        if let Some((ty, min, max)) = ty {
            if n.fract() != 0.0 || !(min..=max).contains(&n) {
                return self.err("Integer literal overflow or invalid type declaration character");
            }
            return Ok(Expr::Call(Box::new(Expr::Name(format!("\0{ty}"))), vec![Arg { name: None, value: Some(Expr::Num(n, true)) }]));
        }
        Ok(Expr::Num(n, integer))
    }
}
fn builtin(name: &str) -> Option<&'static str> {
    match name.to_ascii_lowercase().as_str() {
        "leftb" | "rightb" | "midb" | "chrb" | "left" | "right" | "mid" | "trim" | "ltrim" | "rtrim" | "ucase" | "lcase" | "chr" | "chrw" | "space"
        | "string" | "str" | "hex" | "oct" | "format" | "input" | "environ" | "curdir" | "command" | "dir" | "error" => Some("String"),
        "cverr" => Some("Variant"),
        "iserror" => Some("Boolean"),
        "csng" => Some("Single"),
        "cdbl" => Some("Double"),
        "cbyte" => Some("Byte"),
        "cint" => Some("Integer"),
        "clng" => Some("Long"),
        "clnglng" => Some("LongLong"),
        "ccur" => Some("Currency"),
        "cstr" => Some("String"),
        _ => None,
    }
}
pub(super) fn audit(m: &mut ModuleAst, tokens: &[Token], decls: &BTreeMap<(String, String), String>, project: bool) -> PResult<()> {
    let candidates: BTreeSet<String> =
        tokens.iter().filter(|t| t.suffix.is_some()).filter_map(|t| if let Tok::Ident(n) = &t.tok { Some(n.to_ascii_lowercase()) } else { None }).collect();
    if candidates.is_empty() {
        return Ok(());
    }
    let proc_lines: BTreeMap<_, _> = m.procs.iter().map(|p| (p.line, p.name.to_ascii_lowercase())).collect();
    let proc_types: BTreeMap<_, _> = m
        .procs
        .iter()
        .filter(|p| p.kind != ProcKind::PropertyLet && p.kind != ProcKind::PropertySet)
        .map(|p| (p.name.to_ascii_lowercase(), p.ret_ty.clone().unwrap_or_else(|| "Variant".into())))
        .collect();
    let mut known = decls.clone();
    let mut required: BTreeMap<(String, String), char> = BTreeMap::new();
    let mut implicit: BTreeMap<String, Vec<VarDecl>> = BTreeMap::new();
    let mut scope = String::new();
    let mut in_type = false;
    for (i, t) in tokens.iter().enumerate() {
        let Tok::Ident(name) = &t.tok else { continue };
        let lower = name.to_ascii_lowercase();
        let prev = tokens.get(i.wrapping_sub(1)).map(|t| &t.tok);
        if lower == "type"
            && (matches!(prev, None | Some(Tok::Newline | Tok::Colon))
                || matches!(prev,Some(Tok::Ident(n))if n.eq_ignore_ascii_case("public") || n.eq_ignore_ascii_case("private")))
        {
            in_type = true;
        }
        if in_type {
            if lower == "type" && matches!(prev,Some(Tok::Ident(n))if n.eq_ignore_ascii_case("end")) {
                in_type = false;
            }
            continue;
        }
        if let Some(name) = proc_lines.get(&t.line) {
            scope = name.clone();
        }
        if matches!(lower.as_str(), "sub" | "function" | "property") && matches!(prev,Some(Tok::Ident(n))if n.eq_ignore_ascii_case("end")) {
            scope.clear();
        }
        if !candidates.contains(&lower) {
            continue;
        }
        if matches!(tokens.get(i + 1).map(|t| &t.tok), Some(Tok::Assign)) {
            continue;
        }
        let member = matches!(prev, Some(Tok::Dot));
        if !member && t.suffix.is_none() && required.contains_key(&(scope.clone(), lower.clone())) {
            return Err((t.line, "Type-declaration character required for an implicitly declared variable".into()));
        }
        let expected = if member {
            let receiver = tokens.get(i.wrapping_sub(2)).and_then(|t| if let Tok::Ident(n) = &t.tok { Some(n.as_str()) } else { None });
            let qualified = receiver.and_then(|n| known.get(&(String::new(), format!("{}.{}", n.to_ascii_lowercase(), lower))).cloned());
            if qualified.is_some() {
                qualified
            } else if receiver.is_some_and(|n| n.eq_ignore_ascii_case("Me")) {
                proc_types.get(&lower).cloned().or_else(|| known.get(&(String::new(), lower.clone())).cloned())
            } else if receiver.is_some_and(|n| matches!(n.to_ascii_lowercase().as_str(), "thisworkbook" | "activesheet" | "application")) {
                match lower.as_str() {
                    "name" | "path" | "fullname" => Some("String".into()),
                    "saved" | "enableevents" => Some("Boolean".into()),
                    _ => None,
                }
            } else {
                None
            }
        } else {
            known
                .get(&(scope.clone(), lower.clone()))
                .or_else(|| known.get(&(String::new(), lower.clone())))
                .cloned()
                .or_else(|| proc_types.get(&lower).cloned())
                .or_else(|| builtin(name).map(str::to_owned))
        };
        let actual = if let Some(expected) = expected {
            expected
        } else if member {
            if t.suffix.is_some() {
                return Err((t.line, "Cannot statically resolve this member's declaration character".into()));
            } else {
                continue;
            }
        } else {
            if scope.is_empty() || !project {
                continue;
            }
            if m.option_explicit {
                return Err((t.line, format!("Variable not defined ({name})")));
            }
            let ty = t
                .suffix
                .and_then(suffix)
                .map(str::to_owned)
                .or_else(|| lower.chars().next().and_then(|c| m.default_types.get(&c).or_else(|| m.default_types.get(&'*')).cloned()))
                .unwrap_or_else(|| "Variant".into());
            if let Some(c) = t.suffix {
                required.insert((scope.clone(), lower.clone()), c);
            }
            known.insert((scope.clone(), lower.clone()), ty.clone());
            implicit.entry(scope.clone()).or_default().push(VarDecl {
                name: name.clone(),
                dims: None,
                ty: Some(ty.clone()),
                new_object: false,
                with_events: false,
                fixed_len: None,
            });
            ty
        };
        if let Some(suffix) = t.suffix.and_then(suffix)
            && normalize(&actual) != normalize(suffix)
        {
            return Err((t.line, format!("Type declaration character does not match declared data type ({name}: {actual})")));
        }
    }
    for p in &mut m.procs {
        if let Some(vars) = implicit.remove(&p.name.to_ascii_lowercase()) {
            p.body.insert(0, Line { line: p.line, stmt: Stmt::Dim(vars) });
        }
    }
    Ok(())
}

pub(super) fn infer(e: &Expr, decls: &BTreeMap<(String, String), String>, scope: &str) -> Option<String> {
    Some(match e {
        Expr::Num(n, true) if (i16::MIN as f64..=i16::MAX as f64).contains(n) => "Integer".into(),
        Expr::Num(n, true) if (i32::MIN as f64..=i32::MAX as f64).contains(n) => "Long".into(),
        Expr::Num(_, _) => "Double".into(),
        Expr::Single(_) => "Single".into(),
        Expr::Date(_) => "Date".into(),
        Expr::Wide(_) => "LongLong".into(),
        Expr::Currency(_) => "Currency".into(),
        Expr::Str(_) => "String".into(),
        Expr::Bool(_) => "Boolean".into(),
        Expr::Unary(_, a) => return infer(a, decls, scope),
        Expr::Name(n) => {
            return decls.get(&(scope.to_owned(), n.to_ascii_lowercase())).or_else(|| decls.get(&(String::new(), n.to_ascii_lowercase()))).cloned();
        }
        Expr::Call(f, _) => {
            if let Expr::Name(n) = &**f {
                n.strip_prefix('\0')?.into()
            } else {
                return None;
            }
        }
        _ => return None,
    })
}
