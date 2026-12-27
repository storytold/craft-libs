//! Parses a module's tokens into a [`ModuleAst`] ([MS-VBAL] §5). Errors are VBA's compile errors:
//! (line, message).

mod control;
mod typechars;
use super::ast::{
    Arg, BinOp, CaseTest, ExitKind, Expr, Line, ModuleAst, NativeDecl, OnError, Param, PrintItem, Proc, ProcKind, RecordDecl, Stmt, UnOp, VarDecl,
};
use super::lexer::{Tok, Token, lex};

pub type PResult<T> = Result<T, (u32, String)>;

/// Deepest nesting of blocks and expressions.
const MAX_DEPTH: u32 = 100;

struct Parser {
    defaults: std::collections::BTreeMap<char, String>,
    declarations: std::collections::BTreeMap<(String, String), String>,
    const_types: std::collections::BTreeMap<String, String>,
    scope: String,
    toks: Vec<Token>,
    pos: usize,
    depth: u32,
}

/// Words that end a block (checked at the start of a statement).
type Terminator = &'static [&'static str];

const END_IF: Terminator = &["end", "if"];
const ELSE: Terminator = &["else"];
const ELSEIF: Terminator = &["elseif"];
const NEXT: Terminator = &["next"];
const LOOP: Terminator = &["loop"];
const WEND: Terminator = &["wend"];
const CASE: Terminator = &["case"];
const END_SELECT: Terminator = &["end", "select"];
const END_WITH: Terminator = &["end", "with"];
const END_SUB: Terminator = &["end", "sub"];
const END_FUNCTION: Terminator = &["end", "function"];
const END_PROPERTY: Terminator = &["end", "property"];

pub fn parse_module(name: &str, src: &str) -> PResult<ModuleAst> {
    if src.len() > super::lexer::MAX_SOURCE {
        return Err((1, "Source exceeds size limit".into()));
    }
    let (source, default_member) = attributes(src)?;
    let toks = lex(&source)?;
    let mut p = Parser {
        toks,
        pos: 0,
        depth: 0,
        defaults: Default::default(),
        declarations: Default::default(),
        const_types: Default::default(),
        scope: String::new(),
    };
    let mut module = p.module(name)?;
    typechars::audit(&mut module, &p.toks, &p.declarations, false)?;
    module.default_member = default_member;
    module.exposed = src
        .lines()
        .any(|l| l.trim().split_once('=').is_some_and(|(a, b)| a.trim().eq_ignore_ascii_case("Attribute VB_Exposed") && b.trim().eq_ignore_ascii_case("True")));
    Ok(module)
}

/// One bounded debugger expression, without statement injection.
pub fn parse_debug_expression(src: &str) -> PResult<Expr> {
    if src.is_empty() || src.len() > 1024 || src.contains(['\r', '\n', '\0']) {
        return Err((1, "Debugger expressions require one line of at most 1024 bytes".into()));
    }
    let mut p = Parser {
        toks: lex(src)?,
        pos: 0,
        depth: 0,
        defaults: Default::default(),
        declarations: Default::default(),
        const_types: Default::default(),
        scope: String::new(),
    };
    let expr = p.expr()?;
    while p.eat(&Tok::Newline) {}
    if p.peek().is_some() {
        return p.err("Unexpected text after debugger expression");
    }
    Ok(expr)
}
/// Immediate supports one assignment, call or Debug.Print, without editing control flow.
pub fn parse_immediate(src: &str) -> PResult<Stmt> {
    if src.is_empty() || src.len() > 1024 || src.contains(['\r', '\n', '\0']) {
        return Err((1, "Immediate requires one line of at most 1024 bytes".into()));
    }
    let mut p = Parser {
        toks: lex(src)?,
        pos: 0,
        depth: 0,
        defaults: Default::default(),
        declarations: Default::default(),
        const_types: Default::default(),
        scope: String::new(),
    };
    let stmt = p.statement()?.ok_or((1, "Expected an Immediate statement".into()))?;
    while p.eat(&Tok::Newline) {}
    if p.peek().is_some() || !matches!(stmt, Stmt::Assign { .. } | Stmt::AlignSet { .. } | Stmt::Call(..) | Stmt::Print(..)) {
        return p.err("Immediate accepts one assignment, call or Debug.Print");
    }
    Ok(stmt)
}

// Exported VBA stores procedure attributes inside the body. They are metadata, never code.
fn attributes(src: &str) -> PResult<(String, Option<String>)> {
    let mut source = String::with_capacity(src.len());
    let mut default: Option<String> = None;
    for (line_no, line) in src.lines().enumerate() {
        let attr = line.trim().split_once(char::is_whitespace).filter(|(word, _)| word.eq_ignore_ascii_case("Attribute")).map(|(_, rest)| rest);
        if let Some(attr) = attr {
            if let Some((lhs, rhs)) = attr.split_once('=')
                && let Some((name, tag)) = lhs.trim().split_once('.')
                && tag.eq_ignore_ascii_case("VB_UserMemId")
                && rhs.split_whitespace().next() == Some("0")
            {
                if default.as_ref().is_some_and(|old| !old.eq_ignore_ascii_case(name)) {
                    return Err((line_no as u32 + 1, "Ambiguous default member".into()));
                }
                default = Some(name.to_string());
            }
        } else {
            source.push_str(line);
        }
        source.push('\n');
    }
    Ok((source, default))
}

impl Parser {
    fn peek(&self) -> Option<&Tok> {
        self.toks.get(self.pos).map(|t| &t.tok)
    }
    fn peek_at(&self, n: usize) -> Option<&Tok> {
        self.toks.get(self.pos + n).map(|t| &t.tok)
    }
    fn line(&self) -> u32 {
        self.toks.get(self.pos).or_else(|| self.toks.last()).map(|t| t.line).unwrap_or(1)
    }
    fn bump(&mut self) -> Option<Tok> {
        let t = self.toks.get(self.pos).map(|t| t.tok.clone());
        self.pos += 1;
        t
    }
    fn err<T>(&self, msg: impl Into<String>) -> PResult<T> {
        Err((self.line(), msg.into()))
    }
    fn is_kw_at(&self, n: usize, kw: &str) -> bool {
        matches!(self.peek_at(n), Some(Tok::Ident(s)) if s.eq_ignore_ascii_case(kw))
    }
    fn is_kw(&self, kw: &str) -> bool {
        self.is_kw_at(0, kw)
    }
    fn eat_kw(&mut self, kw: &str) -> bool {
        if self.is_kw(kw) {
            self.pos += 1;
            true
        } else {
            false
        }
    }
    fn expect_kw(&mut self, kw: &str) -> PResult<()> {
        if self.eat_kw(kw) { Ok(()) } else { self.err(format!("Expected: {kw}")) }
    }
    fn eat(&mut self, t: &Tok) -> bool {
        if self.peek() == Some(t) {
            self.pos += 1;
            true
        } else {
            false
        }
    }
    fn expect(&mut self, t: &Tok, what: &str) -> PResult<()> {
        if self.eat(t) { Ok(()) } else { self.err(format!("Expected: {what}")) }
    }
    fn ident(&mut self) -> PResult<String> {
        match self.peek() {
            Some(Tok::Ident(s)) => {
                let s = s.clone();
                self.pos += 1;
                Ok(s)
            }
            _ => self.err("Expected: identifier"),
        }
    }
    fn at_stmt_end(&self) -> bool {
        matches!(self.peek(), None | Some(Tok::Newline | Tok::Colon)) || self.is_kw("else")
    }
    fn skip_line(&mut self) {
        while !matches!(self.peek(), None | Some(Tok::Newline)) {
            self.pos += 1;
        }
    }
    fn skip_seps(&mut self) {
        while matches!(self.peek(), Some(Tok::Newline | Tok::Colon)) {
            self.pos += 1;
        }
    }
    fn end_stmt(&mut self) -> PResult<()> {
        if self.at_stmt_end() { Ok(()) } else { self.err("Expected: end of statement") }
    }
    fn at_terminator(&self, t: Terminator) -> bool {
        t.iter().enumerate().all(|(i, kw)| self.is_kw_at(i, kw))
    }
    fn enter(&mut self) -> PResult<()> {
        self.depth += 1;
        if self.depth > MAX_DEPTH { self.err("Out of memory (nested too deeply)") } else { Ok(()) }
    }

    // ------------------------------------------------------------ module level

    fn module(&mut self, name: &str) -> PResult<ModuleAst> {
        let mut m = ModuleAst { name: name.to_string(), ..Default::default() };
        loop {
            self.skip_seps();
            if self.peek().is_none() {
                break;
            }
            if self.eat_kw("attribute") {
                // Attributes are extracted separately; executable declarations are parsed below.
                self.skip_line();
                continue;
            }
            if self.eat_kw("implements") {
                let name = self.ident()?;
                if m.implements.iter().any(|n| n.eq_ignore_ascii_case(&name)) {
                    return self.err("Duplicate Implements interface");
                }
                m.implements.push(name);
                self.end_stmt()?;
                continue;
            }
            if self.eat_kw("option") {
                if self.eat_kw("explicit") {
                    m.option_explicit = true;
                } else if self.eat_kw("base") {
                    m.option_base = match self.bump() {
                        Some(Tok::Num(n, _)) if n == 0.0 || n == 1.0 => n as i64,
                        _ => return self.err("Expected: 0 or 1"),
                    };
                } else if self.eat_kw("compare") {
                    m.compare_text = self.eat_kw("text");
                    let _ = self.eat_kw("binary") || self.eat_kw("database");
                } else if self.eat_kw("private") {
                    self.expect_kw("module")?;
                }
                self.end_stmt()?;
                continue;
            }
            if self.def_type()? {
                if !m.vars.is_empty() || !m.procs.is_empty() || !m.records.is_empty() || !m.consts.is_empty() {
                    return self.err("Deftype statements must precede declarations");
                }
                continue;
            }
            let mut public = true;
            let mut scoped = false;
            if self.eat_kw("public") || self.eat_kw("global") {
                scoped = true;
            } else if self.eat_kw("private") {
                public = false;
                scoped = true;
            } else if self.eat_kw("friend") {
                scoped = true;
            }
            if self.eat_kw("event") {
                let name = self.ident()?;
                let params = self.parameters()?;
                if !public || params.iter().any(|p| p.optional || p.param_array) || m.events.iter().any(|(n, _)| n.eq_ignore_ascii_case(&name)) {
                    return self.err("Invalid Event declaration");
                }
                m.events.push((name, params));
                self.end_stmt()?;
                continue;
            }
            if self.eat_kw("declare") {
                let ptr_safe = self.eat_kw("ptrsafe");
                let function = self.eat_kw("function");
                if !function {
                    self.expect_kw("sub")?;
                }
                let suffix = self.toks.get(self.pos).and_then(|t| t.suffix);
                let name = self.ident()?;
                self.expect_kw("lib")?;
                let library = match self.bump() {
                    Some(Tok::Str(s)) => s,
                    _ => return self.err("Declare requires a literal library name"),
                };
                let alias = if self.eat_kw("alias") {
                    match self.bump() {
                        Some(Tok::Str(s)) => s,
                        _ => return self.err("Declare Alias requires a literal entry point"),
                    }
                } else {
                    name.clone()
                };
                let scope = std::mem::replace(&mut self.scope, format!("\0declare.{name}"));
                let params = self.parameters()?;
                self.scope = scope;
                let explicit = self.type_name()?;
                let ret_ty = if function {
                    self.decl_type(&name, suffix, explicit, true)?
                } else {
                    if suffix.is_some() {
                        return self.err("A Sub cannot have a type declaration character");
                    }
                    explicit
                };
                if (!function && ret_ty.is_some())
                    || params.iter().any(|p| p.optional || p.param_array)
                    || m.declares.iter().any(|d| d.name.eq_ignore_ascii_case(&name))
                {
                    return self.err("Invalid Declare signature");
                }
                m.declares.push(NativeDecl { name, library, alias, public, ptr_safe, function, params, ret_ty });
                self.end_stmt()?;
                continue;
            }
            let is_static = self.eat_kw("static");
            if self.is_kw("sub") || self.is_kw("function") || self.is_kw("property") {
                let mut proc = self.procedure(public)?;
                proc.is_static = is_static;
                m.procs.push(proc);
                continue;
            }
            if self.eat_kw("enum") {
                self.enumeration(&mut m, public)?;
                continue;
            }
            if self.eat_kw("type") {
                let name = self.ident()?;
                if name.len() > 128 {
                    return self.err("Type name exceeds 128 bytes");
                }
                if m.records.iter().any(|r| r.name.eq_ignore_ascii_case(&name)) {
                    return self.err("Duplicate Type name");
                }
                let old_scope = std::mem::replace(&mut self.scope, format!("\0record.{name}"));
                self.end_stmt()?;
                let mut fields = Vec::new();
                loop {
                    self.skip_seps();
                    if self.at_terminator(&["end", "type"]) {
                        self.pos += 2;
                        break;
                    }
                    if self.peek().is_none() {
                        return self.err("Expected: End Type");
                    }
                    if self.is_kw("withevents") {
                        return self.err("WithEvents is not a Type field");
                    }
                    let declarations = self.var_list()?;
                    for d in declarations {
                        if d.name.len() > 128 || d.ty.as_ref().is_some_and(|n| n.len() > 256) {
                            return self.err("Type field identifier exceeds its limit");
                        }
                        if d.ty.is_none() || d.new_object || d.with_events || fields.iter().any(|f: &VarDecl| f.name.eq_ignore_ascii_case(&d.name)) {
                            return self.err("Invalid or duplicate Type field");
                        }
                        fields.push(d);
                    }
                    if fields.len() > 256 {
                        return self.err("Type has too many fields");
                    }
                    self.end_stmt()?;
                }
                if fields.is_empty() {
                    return self.err("Type must have fields");
                }
                m.records.push(RecordDecl { name, public, fields });
                self.scope = old_scope;
                continue;
            }
            if self.eat_kw("const") {
                for (n, e) in self.const_list()? {
                    m.consts.push((n, e, public && scoped));
                }
                self.end_stmt()?;
                continue;
            }
            if self.eat_kw("dim") || scoped {
                // Module variables: Dim and Private are private, Public and Global public.
                let module_public = scoped && public;
                for d in self.var_list()? {
                    m.vars.push((d, module_public));
                }
                self.end_stmt()?;
                continue;
            }
            return self.err("Invalid outside procedure");
        }
        m.default_types = self.defaults.clone();
        m.const_types = self.const_types.clone();
        m.type_declarations = self.declarations.clone();
        Ok(m)
    }

    fn enumeration(&mut self, m: &mut ModuleAst, public: bool) -> PResult<()> {
        let enum_name = self.ident()?;
        if m.enums.iter().any(|(n, _, _)| n.eq_ignore_ascii_case(&enum_name)) {
            return self.err("Duplicate Enum name");
        }
        let enum_start = m.consts.len();
        let mut prev: Option<String> = None;
        loop {
            self.skip_seps();
            if self.peek().is_none() {
                return self.err("Expected: End Enum");
            }
            if self.at_terminator(&["end", "enum"]) {
                self.pos += 2;
                m.enums.push((enum_name, public, m.consts.get(enum_start..).unwrap_or_default().iter().map(|(n, _, _)| n.clone()).collect()));
                return Ok(());
            }
            let name = self.ident()?;
            if m.consts.iter().any(|(n, _, _)| n.eq_ignore_ascii_case(&name)) {
                return self.err("Duplicate enumeration member name is not supported");
            }
            let value = if self.eat(&Tok::Op("=")) {
                self.expr()?
            } else {
                match &prev {
                    Some(p) => Expr::Binary(BinOp::Add, Box::new(Expr::Name(p.clone())), Box::new(Expr::Num(1.0, true))),
                    None => Expr::Num(0.0, true),
                }
            };
            m.consts.push((name.clone(), value, public));
            prev = Some(name);
            self.end_stmt()?;
        }
    }

    fn type_name(&mut self) -> PResult<Option<String>> {
        if !self.eat_kw("as") {
            return Ok(None);
        }
        let _ = self.eat_kw("new");
        let mut t = self.ident()?;
        // `As Excel.Range`, `As String * 10`.
        while self.eat(&Tok::Dot) {
            t.push('.');
            t.push_str(&self.ident()?);
        }
        if t.eq_ignore_ascii_case("Decimal") {
            return self.err("Decimal is a Variant subtype; use As Variant and CDec");
        }
        if t.eq_ignore_ascii_case("LongLong") && usize::BITS != 64 {
            return self.err("LongLong requires a 64-bit VBA host");
        }
        Ok(Some(t))
    }

    fn bounds(&mut self) -> PResult<Vec<(Option<Expr>, Expr)>> {
        // After `(`.
        let mut dims = Vec::new();
        if self.eat(&Tok::RParen) {
            return Ok(dims);
        }
        loop {
            let a = self.expr()?;
            if self.eat_kw("to") {
                let b = self.expr()?;
                dims.push((Some(a), b));
            } else {
                dims.push((None, a));
            }
            if self.eat(&Tok::RParen) {
                break;
            }
            self.expect(&Tok::Comma, ", or )")?;
        }
        if dims.len() > 60 {
            return self.err("Too many dimensions");
        }
        Ok(dims)
    }

    fn var_list(&mut self) -> PResult<Vec<VarDecl>> {
        let mut out = Vec::new();
        loop {
            let with_events = self.eat_kw("withevents");
            let suffix = self.toks.get(self.pos).and_then(|t| t.suffix);
            let name = self.ident()?;
            let dims = if self.eat(&Tok::LParen) { Some(self.bounds()?) } else { None };
            let new_object = self.is_kw("as") && self.is_kw_at(1, "new");
            let explicit = self.type_name()?;
            let ty = self.decl_type(&name, suffix, explicit, true)?;
            let fixed_len = if self.eat(&Tok::Op("*")) {
                if !ty.as_deref().is_some_and(|t| t.eq_ignore_ascii_case("String")) {
                    return self.err("Only String supports a fixed length");
                }
                Some(self.expr()?)
            } else {
                None
            };
            if with_events && (dims.is_some() || new_object || ty.is_none()) {
                return self.err("WithEvents requires a non-array class variable without As New");
            }
            out.push(VarDecl { name, dims, ty, new_object, with_events, fixed_len });
            if !self.eat(&Tok::Comma) {
                break;
            }
        }
        Ok(out)
    }

    fn const_list(&mut self) -> PResult<Vec<(String, Expr)>> {
        let mut out = Vec::new();
        loop {
            let suffix = self.toks.get(self.pos).and_then(|t| t.suffix);
            let name = self.ident()?;
            let explicit = self.type_name()?;
            let ty = self.decl_type(&name, suffix, explicit, false)?;
            if let Some(ty) = &ty {
                self.const_types.insert(format!("{}.{}", self.scope, name.to_ascii_lowercase()), ty.clone());
            }
            self.expect(&Tok::Op("="), "=")?;
            let expr = self.expr()?;
            if ty.is_none()
                && let Some(inferred) = typechars::infer(&expr, &self.declarations, &self.scope)
            {
                self.declarations.insert((self.scope.clone(), name.to_ascii_lowercase()), inferred);
            }
            out.push((name, expr));
            if !self.eat(&Tok::Comma) {
                break;
            }
        }
        Ok(out)
    }

    fn procedure(&mut self, public: bool) -> PResult<Proc> {
        let line = self.line();
        let (kind, end) = if self.eat_kw("sub") {
            (ProcKind::Sub, END_SUB)
        } else if self.eat_kw("function") {
            (ProcKind::Function, END_FUNCTION)
        } else {
            self.expect_kw("property")?;
            let k = if self.eat_kw("get") {
                ProcKind::PropertyGet
            } else if self.eat_kw("let") {
                ProcKind::PropertyLet
            } else {
                self.expect_kw("set")?;
                ProcKind::PropertySet
            };
            (k, END_PROPERTY)
        };
        let suffix = self.toks.get(self.pos).and_then(|t| t.suffix);
        let name = self.ident()?;
        let old_scope = std::mem::replace(&mut self.scope, name.to_ascii_lowercase());
        let params = self.parameters()?;
        let explicit = self.type_name()?;
        let ret_ty = if kind == ProcKind::Sub {
            if suffix.is_some() {
                return self.err("A Sub cannot have a type declaration character");
            }
            explicit
        } else {
            self.decl_type(&name, suffix, explicit, true)?
        };
        self.end_stmt()?;
        let (body, _) = self.block(&[end])?;
        control::validate_branches(&body)?;
        self.pos += end.len();
        self.scope = old_scope;
        Ok(Proc { is_static: false, name, kind, params, body, public, ret_ty, line })
    }

    fn parameters(&mut self) -> PResult<Vec<Param>> {
        let mut params = Vec::new();
        if self.eat(&Tok::LParen) && !self.eat(&Tok::RParen) {
            loop {
                let optional = self.eat_kw("optional");
                let by_val = if self.eat_kw("byval") {
                    true
                } else {
                    let _ = self.eat_kw("byref");
                    false
                };
                let param_array = self.eat_kw("paramarray");
                let suffix = self.toks.get(self.pos).and_then(|t| t.suffix);
                let pname = self.ident()?;
                let array = self.eat(&Tok::LParen);
                if array {
                    self.expect(&Tok::RParen, ")")?;
                }
                let explicit = self.type_name()?;
                let ty = self.decl_type(&pname, suffix, explicit, true)?;
                let default = if self.eat(&Tok::Op("=")) { Some(self.expr()?) } else { None };
                params.push(Param { name: pname, by_val, array, optional: optional || param_array, default, param_array, ty });
                if self.eat(&Tok::RParen) {
                    break;
                }
                self.expect(&Tok::Comma, ", or )")?;
            }
        }
        Ok(params)
    }

    // ------------------------------------------------------------ statements

    /// Statements up to one of `ends` (not consumed); which one was reached.
    fn block(&mut self, ends: &[Terminator]) -> PResult<(Vec<Line>, Terminator)> {
        self.enter()?;
        let mut out = Vec::new();
        loop {
            self.skip_seps();
            if self.peek().is_none() {
                let want = ends.first().map(|t| t.join(" ")).unwrap_or_default();
                return self.err(format!("Expected: {}", title(&want)));
            }
            if let Some(t) = ends.iter().find(|t| self.at_terminator(t)) {
                self.depth -= 1;
                return Ok((out, t));
            }
            // A label at the start of a line: `name:` or a line number.
            let at_line_start = self.pos == 0 || matches!(self.toks.get(self.pos.wrapping_sub(1)).map(|t| &t.tok), Some(Tok::Newline));
            if at_line_start {
                match (self.peek(), self.peek_at(1)) {
                    (Some(Tok::Ident(n)), Some(Tok::Colon)) if !is_reserved(n) => {
                        let line = self.line();
                        let n = n.clone();
                        self.pos += 2;
                        out.push(Line { line, stmt: Stmt::Label(n) });
                        continue;
                    }
                    (Some(Tok::Num(n, true)), _) => {
                        let line = self.line();
                        let n = format!("{n}");
                        self.pos += 1;
                        let _ = self.eat(&Tok::Colon);
                        out.push(Line { line, stmt: Stmt::Label(n) });
                        continue;
                    }
                    _ => {}
                }
            }
            let line = self.line();
            if let Some(stmt) = self.statement()? {
                out.push(Line { line, stmt });
            }
            if !self.at_stmt_end() {
                return self.err("Expected: end of statement");
            }
        }
    }

    /// One statement on the rest of the line (single-line `If`): up to `Else` or the line's end.
    fn inline_block(&mut self) -> PResult<Vec<Line>> {
        let mut out = Vec::new();
        loop {
            while self.eat(&Tok::Colon) {}
            if matches!(self.peek(), None | Some(Tok::Newline)) || self.is_kw("else") {
                return Ok(out);
            }
            let line = self.line();
            if let Some(stmt) = self.statement()? {
                out.push(Line { line, stmt });
            }
            if !self.at_stmt_end() {
                return self.err("Expected: end of statement");
            }
        }
    }

    /// The `Print #` and `Write #` output list ([MS-VBAL] 5.4.5.8.1): expressions, Spc/Tab
    /// clauses and `,`/`;` char positions, up to the end of the statement.
    fn output_list(&mut self) -> PResult<Vec<PrintItem>> {
        let mut items = Vec::new();
        while !self.at_stmt_end() {
            items.push(if self.eat(&Tok::Semi) {
                PrintItem::Semicolon
            } else if self.eat(&Tok::Comma) {
                PrintItem::Comma
            } else if self.eat_kw("spc") {
                self.expect(&Tok::LParen, "(")?;
                let n = self.expr()?;
                self.expect(&Tok::RParen, ")")?;
                PrintItem::Space(n)
            } else if self.eat_kw("tab") {
                let n = if self.eat(&Tok::LParen) {
                    let n = self.expr()?;
                    self.expect(&Tok::RParen, ")")?;
                    Some(n)
                } else {
                    None
                };
                PrintItem::Tab(n)
            } else {
                PrintItem::Expression(self.expr()?)
            });
            if items.len() > 4096 {
                return self.err("Output list exceeds 4096 items");
            }
        }
        Ok(items)
    }

    fn file_open_statement(&mut self) -> PResult<Stmt> {
        self.pos += 1;
        let path = self.expr()?;
        self.expect_kw("for")?;
        let mode = self.ident()?.to_ascii_lowercase();
        if !matches!(mode.as_str(), "binary" | "random" | "input" | "output" | "append") {
            return self.err("Expected Binary, Random, Input, Output or Append");
        }
        let access = if self.eat_kw("access") {
            let a = self.ident()?.to_ascii_lowercase();
            if a == "read" && self.eat_kw("write") {
                "readwrite".into()
            } else if matches!(a.as_str(), "read" | "write") {
                a
            } else {
                return self.err("Expected Read or Write");
            }
        } else {
            match mode.as_str() {
                "input" => "read",
                "output" | "append" => "write",
                _ => "readwrite",
            }
            .into()
        };
        // [lock] between [Access] and As: Shared, Lock Read [Write] or Lock Write.
        let lock = if self.eat_kw("shared") {
            "shared".to_string()
        } else if self.eat_kw("lock") {
            if self.eat_kw("read") {
                if self.eat_kw("write") { "lockreadwrite" } else { "lockread" }.to_string()
            } else if self.eat_kw("write") {
                "lockwrite".to_string()
            } else {
                return self.err("Expected Read or Write");
            }
        } else {
            "shared".to_string()
        };
        self.expect_kw("as")?;
        self.eat(&Tok::Hash);
        let number = self.expr()?;
        let length = if self.eat_kw("len") {
            self.expect(&Tok::Op("="), "=")?;
            Some(self.expr()?)
        } else {
            None
        };
        Ok(Stmt::FileOpen { path, number, mode, access, lock, length })
    }

    fn file_lock_statement(&mut self, unlock: bool) -> PResult<Stmt> {
        self.pos += 1;
        self.eat(&Tok::Hash);
        let number = self.expr()?;
        let range = if self.eat(&Tok::Comma) {
            if self.eat_kw("to") {
                Some((Expr::Num(1.0, true), Some(self.expr()?)))
            } else {
                let start = self.expr()?;
                let end = if self.eat_kw("to") { Some(self.expr()?) } else { None };
                Some((start, end))
            }
        } else {
            None
        };
        Ok(Stmt::FileLock { unlock, number, range })
    }

    fn file_input_statement(&mut self) -> PResult<Stmt> {
        self.pos += 1;
        self.expect(&Tok::Hash, "#")?;
        let number = self.expr()?;
        self.expect(&Tok::Comma, ",")?;
        let mut targets = vec![self.postfix()?];
        while self.eat(&Tok::Comma) {
            targets.push(self.postfix()?);
            if targets.len() > 4096 {
                return self.err("Input variable list exceeds 4096 items");
            }
        }
        Ok(Stmt::FileInput { number, targets })
    }

    fn statement(&mut self) -> PResult<Option<Stmt>> {
        let Some(Tok::Ident(word)) = self.peek().cloned() else {
            if self.peek() == Some(&Tok::Dot) {
                return self.expr_statement().map(Some);
            }
            return self.err("Expected: statement");
        };
        let w = word.to_ascii_lowercase();
        Ok(Some(match w.as_str() {
            "open" => self.file_open_statement()?,
            "lock" | "unlock" => self.file_lock_statement(w == "unlock")?,
            "print" => {
                self.pos += 1;
                self.expect(&Tok::Hash, "#")?;
                let number = self.expr()?;
                self.expect(&Tok::Comma, ",")?;
                Stmt::FilePrint { number, items: self.output_list()? }
            }
            "write" if self.peek_at(1) == Some(&Tok::Hash) => {
                self.pos += 1;
                self.expect(&Tok::Hash, "#")?;
                let number = self.expr()?;
                self.expect(&Tok::Comma, ",")?;
                Stmt::FileWrite { number, items: self.output_list()? }
            }
            "input" if self.peek_at(1) == Some(&Tok::Hash) => self.file_input_statement()?,
            "width" if self.peek_at(1) == Some(&Tok::Hash) => {
                self.pos += 1;
                self.expect(&Tok::Hash, "#")?;
                let number = self.expr()?;
                self.expect(&Tok::Comma, ",")?;
                Stmt::FileWidth(number, self.expr()?)
            }
            "line" if self.is_kw_at(1, "input") => {
                self.pos += 2;
                self.eat(&Tok::Hash);
                let number = self.expr()?;
                self.expect(&Tok::Comma, ",")?;
                Stmt::FileLineInput { number, target: self.postfix()? }
            }
            "close" => {
                self.pos += 1;
                let mut n = Vec::new();
                while !self.at_stmt_end() {
                    self.eat(&Tok::Hash);
                    n.push(self.expr()?);
                    if !self.eat(&Tok::Comma) {
                        break;
                    }
                }
                Stmt::FileClose(n)
            }
            "seek" => {
                self.pos += 1;
                self.eat(&Tok::Hash);
                let n = self.expr()?;
                self.expect(&Tok::Comma, ",")?;
                Stmt::FileSeek(n, self.expr()?)
            }
            "get" | "put" => {
                self.pos += 1;
                self.eat(&Tok::Hash);
                let number = self.expr()?;
                self.expect(&Tok::Comma, ",")?;
                let position = if self.peek() == Some(&Tok::Comma) { None } else { Some(self.expr()?) };
                self.expect(&Tok::Comma, ",")?;
                let target = self.expr()?;
                Stmt::FileTransfer { write: w == "put", number, position, target }
            }
            "dim" | "static" => {
                self.pos += 1;
                if w == "static" { Stmt::Static(self.var_list()?) } else { Stmt::Dim(self.var_list()?) }
            }
            "raiseevent" => {
                self.pos += 1;
                let name = self.ident()?;
                let args = if self.eat(&Tok::LParen) {
                    if self.peek() == Some(&Tok::RParen) {
                        return self.err("RaiseEvent without arguments must omit parentheses");
                    }
                    self.paren_args()?
                } else {
                    Vec::new()
                };
                if args.iter().any(|a| a.name.is_some() || a.value.is_none()) {
                    return self.err("Event arguments cannot be named or omitted");
                }
                Stmt::RaiseEvent(name, args)
            }
            "redim" => {
                self.pos += 1;
                let preserve = self.eat_kw("preserve");
                let mut vars = Vec::new();
                loop {
                    let name = self.ident()?;
                    self.expect(&Tok::LParen, "(")?;
                    let dims = self.bounds()?;
                    let _ = self.type_name()?;
                    vars.push((name, dims));
                    if !self.eat(&Tok::Comma) {
                        break;
                    }
                }
                Stmt::ReDim { preserve, vars }
            }
            "const" => {
                self.pos += 1;
                Stmt::Const(self.const_list()?)
            }
            "set" => {
                self.pos += 1;
                let target = self.postfix()?;
                self.expect(&Tok::Op("="), "=")?;
                Stmt::Assign { target, value: self.expr()?, set: true }
            }
            "let" => {
                self.pos += 1;
                let target = self.postfix()?;
                self.expect(&Tok::Op("="), "=")?;
                Stmt::Assign { target, value: self.expr()?, set: false }
            }
            "lset" | "rset" => {
                self.pos += 1;
                let target = self.postfix()?;
                self.expect(&Tok::Op("="), "=")?;
                Stmt::AlignSet { right: w == "rset", target, value: self.expr()? }
            }
            "call" => {
                self.pos += 1;
                let target = self.postfix()?;
                match target {
                    Expr::Call(f, args) => Stmt::Call(*f, args),
                    other => Stmt::Call(other, Vec::new()),
                }
            }
            "if" => return self.if_statement().map(Some),
            "select" => return self.select_statement().map(Some),
            "for" => return self.for_statement().map(Some),
            "do" => {
                self.pos += 1;
                let pre = self.loop_condition()?;
                let (body, _) = self.block(&[LOOP])?;
                self.pos += 1;
                let post = self.loop_condition()?;
                if pre.is_some() && post.is_some() {
                    return self.err("Expected: end of statement (a Do loop has one condition)");
                }
                Stmt::Do { pre, post, body }
            }
            "while" => {
                self.pos += 1;
                let cond = self.expr()?;
                let (body, _) = self.block(&[WEND])?;
                self.pos += 1;
                Stmt::While { cond, body }
            }
            "exit" => {
                self.pos += 1;
                let k = if self.eat_kw("sub") {
                    ExitKind::Sub
                } else if self.eat_kw("function") {
                    ExitKind::Function
                } else if self.eat_kw("property") {
                    ExitKind::Property
                } else if self.eat_kw("for") {
                    ExitKind::For
                } else if self.eat_kw("do") {
                    ExitKind::Do
                } else {
                    return self.err("Expected: Do or For or Sub or Function or Property");
                };
                Stmt::Exit(k)
            }
            "with" => {
                self.pos += 1;
                let object = self.expr()?;
                let (body, _) = self.block(&[END_WITH])?;
                self.pos += 2;
                Stmt::With { object, body }
            }
            "error" => {
                self.pos += 1;
                Stmt::Call(Expr::Member(Box::new(Expr::Name("Err".into())), "Raise".into()), vec![Arg { name: None, value: Some(self.expr()?) }])
            }
            "on" if self.is_kw_at(1, "error") => {
                self.pos += 2;
                if self.eat_kw("resume") {
                    self.expect_kw("next")?;
                    Stmt::OnError(OnError::ResumeNext)
                } else {
                    self.expect_kw("goto")?;
                    match self.bump() {
                        Some(Tok::Num(0.0, _)) => Stmt::OnError(OnError::GoToZero),
                        Some(Tok::Op("-")) => {
                            let _ = self.bump();
                            Stmt::OnError(OnError::GoToZero)
                        }
                        Some(Tok::Num(n, _)) => Stmt::OnError(OnError::GoTo(format!("{n}"))),
                        Some(Tok::Ident(l)) => Stmt::OnError(OnError::GoTo(l)),
                        _ => return self.err("Expected: label"),
                    }
                }
            }
            "on" => {
                self.pos += 1;
                let selector = self.expr()?;
                let gosub = self.eat_kw("gosub");
                if !gosub {
                    self.expect_kw("goto")?;
                }
                let mut labels = Vec::new();
                loop {
                    labels.push(match self.bump() {
                        Some(Tok::Ident(label)) if !is_reserved(&label) => label,
                        Some(Tok::Num(n, true)) if (0.0..=65535.0).contains(&n) && n.fract() == 0.0 => format!("{n}"),
                        _ => return self.err("Expected a line label or line number"),
                    });
                    if !self.eat(&Tok::Comma) {
                        break;
                    }
                }
                Stmt::OnBranch { selector, labels, gosub }
            }
            "goto" | "gosub" => {
                let gosub = w == "gosub";
                self.pos += 1;
                match self.bump() {
                    Some(Tok::Ident(l)) => {
                        if gosub {
                            Stmt::GoSub(l)
                        } else {
                            Stmt::GoTo(l)
                        }
                    }
                    Some(Tok::Num(n, _)) => {
                        if gosub {
                            Stmt::GoSub(format!("{n}"))
                        } else {
                            Stmt::GoTo(format!("{n}"))
                        }
                    }
                    _ => return self.err("Expected: label"),
                }
            }
            "return" => {
                self.pos += 1;
                Stmt::Return
            }
            "resume" => {
                self.pos += 1;
                if self.eat_kw("next") {
                    Stmt::ResumeNext
                } else {
                    match self.peek().cloned() {
                        Some(Tok::Ident(l)) => {
                            self.pos += 1;
                            Stmt::ResumeLabel(l)
                        }
                        Some(Tok::Num(n, _)) if n != 0.0 => {
                            self.pos += 1;
                            Stmt::ResumeLabel(format!("{n}"))
                        }
                        Some(Tok::Num(0.0, _)) => {
                            self.pos += 1;
                            Stmt::Resume
                        }
                        _ if self.at_stmt_end() => Stmt::Resume,
                        _ => return self.err("Expected Resume, Resume 0, Resume Next or Resume label"),
                    }
                }
            }
            "erase" => {
                self.pos += 1;
                let mut names = vec![self.ident()?];
                while self.eat(&Tok::Comma) {
                    names.push(self.ident()?);
                }
                Stmt::Erase(names)
            }
            "debug" if self.peek_at(1) == Some(&Tok::Dot) && self.is_kw_at(2, "print") => {
                self.pos += 3;
                let mut items = Vec::new();
                while !self.at_stmt_end() {
                    if self.eat(&Tok::Semi) || self.eat(&Tok::Comma) {
                        continue;
                    }
                    items.push(self.expr()?);
                }
                Stmt::Print(items)
            }
            "end" if matches!(self.peek_at(1), None | Some(Tok::Newline | Tok::Colon)) => {
                self.pos += 1;
                Stmt::End
            }
            "stop" => {
                self.pos += 1;
                Stmt::Stop
            }
            "option" | "attribute" => {
                self.skip_line();
                return Ok(None);
            }
            "else" | "elseif" | "wend" | "loop" | "next" | "case" => return self.err(format!("{} without a block", title(&w))),
            "end" => return self.err(format!("End {} without a block", self.peek_at(1).map(tok_text).unwrap_or_default())),
            _ => self.expr_statement()?,
        }))
    }

    fn loop_condition(&mut self) -> PResult<Option<(bool, Expr)>> {
        if self.eat_kw("while") {
            Ok(Some((false, self.expr()?)))
        } else if self.eat_kw("until") {
            Ok(Some((true, self.expr()?)))
        } else {
            Ok(None)
        }
    }

    fn if_statement(&mut self) -> PResult<Stmt> {
        self.pos += 1;
        let cond = self.expr()?;
        self.expect_kw("then")?;
        if !matches!(self.peek(), None | Some(Tok::Newline)) {
            // Single-line If.
            let then = self.inline_block()?;
            let otherwise = if self.eat_kw("else") { Some(self.inline_block()?) } else { None };
            return Ok(Stmt::If { branches: vec![(cond, then)], otherwise });
        }
        let mut branches = Vec::new();
        let mut otherwise = None;
        let mut cond = cond;
        loop {
            let (body, end) = self.block(&[END_IF, ELSEIF, ELSE])?;
            branches.push((cond, body));
            if end == ELSEIF {
                self.pos += 1;
                cond = self.expr()?;
                self.expect_kw("then")?;
                continue;
            }
            if end == ELSE {
                self.pos += 1;
                let (body, _) = self.block(&[END_IF])?;
                otherwise = Some(body);
            }
            self.pos += 2;
            return Ok(Stmt::If { branches, otherwise });
        }
    }

    fn select_statement(&mut self) -> PResult<Stmt> {
        self.pos += 1;
        self.expect_kw("case")?;
        let expr = self.expr()?;
        self.end_stmt()?;
        let mut cases = Vec::new();
        let mut otherwise = None;
        self.skip_seps();
        loop {
            if self.at_terminator(END_SELECT) {
                self.pos += 2;
                break;
            }
            self.expect_kw("case")?;
            if self.eat_kw("else") {
                let (body, _) = self.block(&[END_SELECT])?;
                otherwise = Some(body);
                continue;
            }
            let mut tests = Vec::new();
            loop {
                if self.eat_kw("is") {
                    let op = match self.bump() {
                        Some(Tok::Op(o)) => cmp_op(o).ok_or((self.line(), "Expected: comparison operator".to_string()))?,
                        _ => return self.err("Expected: comparison operator"),
                    };
                    tests.push(CaseTest::Is(op, self.expr()?));
                } else {
                    let a = self.expr()?;
                    if self.eat_kw("to") {
                        tests.push(CaseTest::Range(a, self.expr()?));
                    } else {
                        tests.push(CaseTest::Value(a));
                    }
                }
                if !self.eat(&Tok::Comma) {
                    break;
                }
            }
            let (body, _) = self.block(&[CASE, END_SELECT])?;
            cases.push((tests, body));
        }
        Ok(Stmt::Select { expr, cases, otherwise })
    }

    fn for_statement(&mut self) -> PResult<Stmt> {
        self.pos += 1;
        if self.eat_kw("each") {
            let var = self.postfix()?;
            self.expect_kw("in")?;
            let collection = self.expr()?;
            let body = self.for_body()?;
            return Ok(Stmt::ForEach { var, collection, body });
        }
        let var = self.postfix()?;
        self.expect(&Tok::Op("="), "=")?;
        let from = self.expr()?;
        self.expect_kw("to")?;
        let to = self.expr()?;
        let step = if self.eat_kw("step") { Some(self.expr()?) } else { None };
        let body = self.for_body()?;
        Ok(Stmt::For { var, from, to, step, body })
    }

    fn for_body(&mut self) -> PResult<Vec<Line>> {
        let (body, _) = self.block(&[NEXT])?;
        self.pos += 1;
        // `Next i` (the variable is optional and not checked).
        if matches!(self.peek(), Some(Tok::Ident(_))) && !self.is_kw("else") {
            self.pos += 1;
        }
        Ok(body)
    }

    fn expr_statement(&mut self) -> PResult<Stmt> {
        let target = self.postfix()?;
        if self.eat(&Tok::Op("=")) {
            return Ok(Stmt::Assign { target, value: self.expr()?, set: false });
        }
        if self.at_stmt_end() {
            return Ok(match target {
                Expr::Call(f, args) => Stmt::Call(*f, args),
                other => Stmt::Call(other, Vec::new()),
            });
        }
        // `Foo a, b` (and `Foo (a), b`: the first argument was parsed with the name).
        let (callee, mut args) = match target {
            Expr::Call(f, args) if self.peek() == Some(&Tok::Comma) => (*f, args),
            other => (other, Vec::new()),
        };
        if self.peek() == Some(&Tok::Comma) {
            self.pos += 1;
        }
        loop {
            if self.at_stmt_end() {
                break;
            }
            if self.peek() == Some(&Tok::Comma) {
                self.pos += 1;
                args.push(Arg { name: None, value: None });
                continue;
            }
            args.push(self.arg()?);
            if !self.eat(&Tok::Comma) {
                break;
            }
            if self.at_stmt_end() {
                args.push(Arg { name: None, value: None });
            }
        }
        Ok(Stmt::Call(callee, args))
    }

    fn arg(&mut self) -> PResult<Arg> {
        if let (Some(Tok::Ident(n)), Some(Tok::Assign)) = (self.peek(), self.peek_at(1)) {
            let name = n.clone();
            self.pos += 2;
            return Ok(Arg { name: Some(name), value: Some(self.expr()?) });
        }
        let _ = self.eat_kw("byval");
        Ok(Arg { name: None, value: Some(self.expr()?) })
    }

    /// After `(`: the arguments up to `)`.
    fn paren_args(&mut self) -> PResult<Vec<Arg>> {
        let mut args = Vec::new();
        if self.eat(&Tok::RParen) {
            return Ok(args);
        }
        loop {
            if matches!(self.peek(), Some(Tok::Comma | Tok::RParen)) {
                args.push(Arg { name: None, value: None });
            } else {
                args.push(self.arg()?);
            }
            if self.eat(&Tok::RParen) {
                break;
            }
            self.expect(&Tok::Comma, ", or )")?;
        }
        if args.len() > 255 {
            return self.err("Too many arguments");
        }
        Ok(args)
    }

    // ------------------------------------------------------------ expressions

    pub fn expr(&mut self) -> PResult<Expr> {
        self.enter()?;
        let e = self.binary(0);
        self.depth -= 1;
        e
    }

    /// Precedence climbing over [MS-VBAL] §5.6.9's operator levels (lowest first).
    fn binary(&mut self, level: usize) -> PResult<Expr> {
        const LEVELS: usize = 10;
        if level >= LEVELS {
            return self.unary();
        }
        if level == 5 && self.eat_kw("not") {
            // `Not` binds looser than comparisons: Not a = b is Not (a = b).
            self.enter()?;
            let e = self.binary(level)?;
            self.depth -= 1;
            return Ok(Expr::Unary(UnOp::Not, Box::new(e)));
        }
        let mut lhs = self.binary(level + 1)?;
        loop {
            let op = match (level, self.peek()) {
                (0, Some(Tok::Ident(s))) if s.eq_ignore_ascii_case("imp") => BinOp::Imp,
                (1, Some(Tok::Ident(s))) if s.eq_ignore_ascii_case("eqv") => BinOp::Eqv,
                (2, Some(Tok::Ident(s))) if s.eq_ignore_ascii_case("xor") => BinOp::Xor,
                (3, Some(Tok::Ident(s))) if s.eq_ignore_ascii_case("or") => BinOp::Or,
                (4, Some(Tok::Ident(s))) if s.eq_ignore_ascii_case("and") => BinOp::And,
                (6, Some(Tok::Op(o))) if cmp_op(o).is_some() => cmp_op(o).unwrap_or(BinOp::Eq),
                (6, Some(Tok::Ident(s))) if s.eq_ignore_ascii_case("like") => BinOp::Like,
                (6, Some(Tok::Ident(s))) if s.eq_ignore_ascii_case("is") => BinOp::Is,
                (7, Some(Tok::Op("&"))) => BinOp::Concat,
                (8, Some(Tok::Op("+"))) => BinOp::Add,
                (8, Some(Tok::Op("-"))) => BinOp::Sub,
                (9, Some(Tok::Ident(s))) if s.eq_ignore_ascii_case("mod") => BinOp::Mod,
                _ => break,
            };
            self.pos += 1;
            let rhs = self.binary(level + 1)?;
            lhs = Expr::Binary(op, Box::new(lhs), Box::new(rhs));
        }
        Ok(lhs)
    }

    /// `\`, then `* /`, then unary minus, then `^`.
    fn unary(&mut self) -> PResult<Expr> {
        let mut lhs = self.mul()?;
        while self.eat(&Tok::Op("\\")) {
            let rhs = self.mul()?;
            lhs = Expr::Binary(BinOp::IntDiv, Box::new(lhs), Box::new(rhs));
        }
        Ok(lhs)
    }

    fn mul(&mut self) -> PResult<Expr> {
        let mut lhs = self.neg()?;
        loop {
            let op = match self.peek() {
                Some(Tok::Op("*")) => BinOp::Mul,
                Some(Tok::Op("/")) => BinOp::Div,
                _ => break,
            };
            self.pos += 1;
            let rhs = self.neg()?;
            lhs = Expr::Binary(op, Box::new(lhs), Box::new(rhs));
        }
        Ok(lhs)
    }

    fn neg(&mut self) -> PResult<Expr> {
        if self.eat(&Tok::Op("-")) {
            if let Some(Token { tok: Tok::Num(n, _), suffix: Some(c), .. }) = self.toks.get(self.pos)
                && ((*c == '%' && *n == 32768.0) || (*c == '&' && *n == 2147483648.0))
                && !matches!(self.toks.get(self.pos + 1).map(|t| &t.tok), Some(Tok::Op("^") | Tok::LParen | Tok::Dot))
            {
                let (n, c) = (-*n, *c);
                self.bump();
                return self.integer_literal(n, true, Some(c));
            }
            // MIN has a positive magnitude one past MAX. Only a directly negated
            // literal is folded; exponentiation must retain its usual precedence.
            if matches!(self.peek(), Some(Tok::Wide(n)) if *n == 1i128 << 63)
                && !matches!(self.toks.get(self.pos + 1).map(|t| &t.tok), Some(Tok::Op("^") | Tok::Dot | Tok::LParen))
            {
                self.bump();
                return Ok(Expr::Wide(i64::MIN));
            }
            if matches!(self.peek(), Some(Tok::Currency(n)) if *n == 1i128 << 63)
                && !matches!(self.toks.get(self.pos + 1).map(|t| &t.tok), Some(Tok::Op("^") | Tok::Dot | Tok::LParen))
            {
                self.pos += 1;
                return Ok(Expr::Currency(super::currency::Currency::from_units(i64::MIN)));
            }
            self.enter()?;
            let e = self.neg()?;
            self.depth -= 1;
            return Ok(Expr::Unary(UnOp::Neg, Box::new(e)));
        }
        if self.eat(&Tok::Op("+")) {
            return self.neg();
        }
        self.pow()
    }

    fn pow(&mut self) -> PResult<Expr> {
        let mut lhs = self.postfix()?;
        while self.eat(&Tok::Op("^")) {
            // The exponent may be negated: 2 ^ -1.
            let rhs = if self.eat(&Tok::Op("-")) { Expr::Unary(UnOp::Neg, Box::new(self.postfix()?)) } else { self.postfix()? };
            lhs = Expr::Binary(BinOp::Pow, Box::new(lhs), Box::new(rhs));
        }
        Ok(lhs)
    }

    fn postfix(&mut self) -> PResult<Expr> {
        let mut e = self.primary()?;
        loop {
            match self.peek() {
                Some(Tok::Dot) => {
                    self.pos += 1;
                    let m = self.ident()?;
                    e = Expr::Member(Box::new(e), m);
                }
                Some(Tok::Bang) => {
                    // `coll!key` is coll("key").
                    self.pos += 1;
                    let key = self.ident()?;
                    e = Expr::Call(Box::new(e), vec![Arg { name: None, value: Some(Expr::Str(key)) }]);
                }
                Some(Tok::LParen) => {
                    self.pos += 1;
                    let args = self.paren_args()?;
                    e = Expr::Call(Box::new(e), args);
                }
                _ => return Ok(e),
            }
        }
    }

    fn primary(&mut self) -> PResult<Expr> {
        match self.bump() {
            Some(Tok::Num(n, int)) => {
                let suffix = self.toks.get(self.pos.saturating_sub(1)).and_then(|t| t.suffix);
                self.integer_literal(n, int, suffix)
            }
            Some(Tok::Single(n)) => Ok(Expr::Single(n)),
            Some(Tok::Date(n)) => Ok(Expr::Date(n)),
            Some(Tok::Wide(n)) => match i64::try_from(n) {
                Ok(n) => Ok(Expr::Wide(n)),
                Err(_) => self.err("LongLong literal overflow"),
            },
            Some(Tok::Currency(n)) => match i64::try_from(n) {
                Ok(n) => Ok(Expr::Currency(super::currency::Currency::from_units(n))),
                Err(_) => self.err("Currency literal overflow"),
            },
            Some(Tok::Str(s)) => Ok(Expr::Str(s)),
            Some(Tok::LParen) => {
                let e = self.expr()?;
                self.expect(&Tok::RParen, ")")?;
                Ok(e)
            }
            Some(Tok::Dot) => Ok(Expr::WithMember(self.ident()?)),
            Some(Tok::Ident(s)) => Ok(match s.to_ascii_lowercase().as_str() {
                "true" => Expr::Bool(true),
                "false" => Expr::Bool(false),
                "nothing" => Expr::Nothing,
                "empty" => Expr::Empty,
                "null" => Expr::Null,
                "typeof" => {
                    self.enter()?;
                    let object = self.postfix()?;
                    self.depth -= 1;
                    self.expect_kw("is")?;
                    Expr::TypeOf(Box::new(object), self.ident()?)
                }
                "new" => {
                    let mut t = self.ident()?;
                    while self.eat(&Tok::Dot) {
                        t = self.ident()?;
                    }
                    Expr::New(t)
                }
                w if is_reserved(w) => {
                    self.pos -= 1;
                    return self.err(format!("Expected: expression (found `{s}`)"));
                }
                _ => Expr::Name(s),
            }),
            Some(t) => {
                self.pos -= 1;
                self.err(format!("Expected: expression (found `{}`)", tok_text(&t)))
            }
            None => self.err("Expected: expression"),
        }
    }
}

fn cmp_op(o: &str) -> Option<BinOp> {
    Some(match o {
        "=" => BinOp::Eq,
        "<>" => BinOp::Ne,
        "<" => BinOp::Lt,
        ">" => BinOp::Gt,
        "<=" => BinOp::Le,
        ">=" => BinOp::Ge,
        _ => return None,
    })
}

/// Words that can't be a name in an expression.
fn is_reserved(w: &str) -> bool {
    matches!(
        w.to_ascii_lowercase().as_str(),
        "then"
            | "else"
            | "elseif"
            | "end"
            | "to"
            | "step"
            | "next"
            | "loop"
            | "wend"
            | "and"
            | "or"
            | "not"
            | "xor"
            | "eqv"
            | "imp"
            | "mod"
            | "is"
            | "like"
            | "dim"
            | "if"
            | "for"
            | "do"
            | "while"
            | "sub"
            | "function"
            | "case"
            | "select"
            | "with"
            | "goto"
            | "exit"
            | "set"
            | "lset"
            | "rset"
            | "on"
            | "gosub"
            | "let"
            | "call"
    )
}

fn tok_text(t: &Tok) -> String {
    match t {
        Tok::Ident(s) => s.clone(),
        Tok::Num(n, _) => format!("{n}"),
        Tok::Single(n) => format!("{n}!"),
        Tok::Date(_) => "date literal".into(),
        Tok::Wide(n) => format!("{n}^"),
        Tok::Currency(n) => format!("Currency({n} scaled units)"),
        Tok::Str(s) => format!("\"{s}\""),
        Tok::Op(o) => (*o).to_string(),
        Tok::LParen => "(".into(),
        Tok::RParen => ")".into(),
        Tok::Comma => ",".into(),
        Tok::Dot => ".".into(),
        Tok::Bang => "!".into(),
        Tok::Semi => ";".into(),
        Tok::Assign => ":=".into(),
        Tok::Colon => ":".into(),
        Tok::Hash => "#".into(),
        Tok::Newline => "end of line".into(),
    }
}

/// `end if` → `End If`.
fn title(s: &str) -> String {
    s.split(' ')
        .map(|w| {
            let mut c = w.chars();
            match c.next() {
                Some(f) => f.to_uppercase().chain(c).collect::<String>(),
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn module(src: &str) -> ModuleAst {
        parse_module("Module1", src).unwrap_or_else(|e| panic!("{e:?}"))
    }

    #[test]
    fn procedures_and_statements_parse() {
        let m = module(
            "Attribute VB_Name = \"Module1\"\r\nOption Explicit\r\nPrivate count As Long\r\nPublic Const Rate = 0.2\r\n\r\n\
             Sub Hello()\r\n  Dim i As Integer, s$\r\n  For i = 1 To 10 Step 2\r\n    If i > 5 Then Exit For Else s = s & i\r\n  Next i\r\n  \
             With Range(\"A1\")\r\n    .Value = \"x\"\r\n    .Font.Bold = True\r\n  End With\r\n  MsgBox \"done\", vbInformation, Title:=\"T\"\r\nEnd Sub\r\n\
             Function Twice(ByVal x As Double, Optional y = 1) As Double\r\n  Select Case x\r\n    Case 1, 2: Twice = 0\r\n    Case 3 To 5\r\n      Twice = x\r\n    \
             Case Is > 10\r\n      Twice = -x ^ 2\r\n    Case Else\r\n      Twice = x * 2\r\n  End Select\r\nEnd Function\r\n",
        );
        assert!(m.option_explicit);
        assert_eq!(m.vars.len(), 1);
        assert_eq!(m.consts.len(), 1);
        assert_eq!(m.procs.len(), 2);
        let hello = &m.procs[0];
        assert_eq!(hello.name, "Hello");
        assert_eq!(hello.body.len(), 4);
        assert!(matches!(&hello.body[3].stmt, Stmt::Call(Expr::Name(n), args) if n == "MsgBox" && args.len() == 3 && args[2].name.as_deref() == Some("Title")));
        let twice = &m.procs[1];
        assert_eq!(twice.params.len(), 2);
        assert!(twice.params[0].by_val && twice.params[1].optional);
        let Stmt::Select { cases, otherwise, .. } = &twice.body[0].stmt else { panic!() };
        assert_eq!(cases.len(), 3);
        assert!(otherwise.is_some());
        // -x ^ 2 is -(x ^ 2).
        let Stmt::Assign { value, .. } = &cases[2].1[0].stmt else { panic!() };
        assert!(matches!(value, Expr::Unary(UnOp::Neg, inner) if matches!(**inner, Expr::Binary(BinOp::Pow, ..))));
    }

    #[test]
    fn file_text_statements_parse() {
        let m = module(
            "Sub A()\r\n  Open p For Input Access Read Lock Read Write As #1\r\n  Open q For Output Shared As #f\r\n  \
             Print #1, \"x\"; Tab(5); Spc(2), 42\r\n  Write #1, \"a\", 1;\r\n  Write #2,\r\n  \
             Input #1, a, b(2), rec.Name\r\n  Width #1, 80\r\n  width = 5\r\nEnd Sub",
        );
        let body = &m.procs[0].body;
        let Stmt::FileOpen { mode, access, lock, length, .. } = &body[0].stmt else { panic!() };
        assert_eq!((mode.as_str(), access.as_str(), lock.as_str(), length.is_none()), ("input", "read", "lockreadwrite", true));
        let Stmt::FileOpen { lock, .. } = &body[1].stmt else { panic!() };
        assert_eq!(lock, "shared");
        let Stmt::FilePrint { items, .. } = &body[2].stmt else { panic!() };
        assert_eq!(items.len(), 7);
        let Stmt::FileWrite { items, .. } = &body[3].stmt else { panic!() };
        assert_eq!(items.len(), 4);
        assert!(matches!(items.last(), Some(PrintItem::Semicolon)));
        assert!(matches!(&body[4].stmt, Stmt::FileWrite { items, .. } if items.is_empty()));
        let Stmt::FileInput { targets, .. } = &body[5].stmt else { panic!() };
        assert_eq!(targets.len(), 3);
        let Stmt::FileWidth(n, w) = &body[6].stmt else { panic!() };
        assert!(matches!(w, Expr::Num(80.0, _)) && matches!(n, Expr::Num(1.0, _)));
        assert!(matches!(&body[7].stmt, Stmt::Assign { .. }));
        assert!(parse_module("M", "Sub A()\r\n Input #1\r\nEnd Sub").is_err());
    }

    #[test]
    fn loops_errors_and_labels() {
        let m = module(
            "Sub A()\r\n  On Error GoTo Fail\r\n  Do While x < 3\r\n    x = x + 1\r\n  Loop\r\n  Do\r\n  Loop Until x > 9\r\n  While False\r\n  Wend\r\n  \
             Exit Sub\r\nFail:\r\n  Debug.Print \"error\"; Err.Number\r\n  Resume Next\r\nEnd Sub",
        );
        let body = &m.procs[0].body;
        assert!(matches!(body[0].stmt, Stmt::OnError(OnError::GoTo(_))));
        assert!(matches!(&body[1].stmt, Stmt::Do { pre: Some((false, _)), post: None, .. }));
        assert!(matches!(&body[2].stmt, Stmt::Do { pre: None, post: Some((true, _)), .. }));
        assert!(matches!(&body[5].stmt, Stmt::Label(l) if l == "Fail"));
        assert!(matches!(&body[6].stmt, Stmt::Print(items) if items.len() == 2));
        assert_eq!(body[6].line, 12);
    }

    #[test]
    fn compile_errors_name_the_line() {
        for (src, line) in
            [("Sub A()\r\n  If x Then\r\n    y = 1\r\nEnd Sub", 4), ("Sub A()\r\n  x = (1 + \r\nEnd Sub", 2), ("Sub A()\r\n  Next\r\nEnd Sub", 2), ("x = 1", 1)]
        {
            let e = parse_module("M", src).unwrap_err();
            assert_eq!(e.0, line, "{src:?}: {e:?}");
        }
        let deep = format!("Sub A()\r\n x = {}1{}\r\nEnd Sub", "(".repeat(500), ")".repeat(500));
        let r = std::thread::Builder::new().stack_size(crate::STACK).spawn(move || parse_module("M", &deep).is_err()).unwrap().join().unwrap();
        assert!(r, "nesting is bounded");
    }

    #[test]
    fn enums_and_declares() {
        let m = module(
            "Declare PtrSafe Function GetTickCount Lib \"kernel32\" () As Long\r\nEnum Color\r\n  Red\r\n  Green = 5\r\n  Blue\r\nEnd Enum\r\nSub A()\r\nEnd Sub",
        );
        assert_eq!(m.consts.len(), 3);
        assert_eq!(m.procs.len(), 1);
    }
}

#[cfg(test)]
mod hostile {
    /// Junk built from VBA's own pieces: every result is a module or a compile error.
    #[test]
    fn junk_never_panics() {
        let pieces = [
            "Sub", "End", "If", "Then", "Else", "For", "Next", "Do", "Loop", "(", ")", ",", ".", ":", "=", "\"x\"", "\r\n", "1", "a", "_", "'", "With",
            "Select", "Case", "Is", "To", "Dim", "As", "Long", "&H", "#", "!", ":=", "Function", "Property", "Get", "Enum", "Type",
        ];
        let mut seed = 0x1234_5678_u64;
        for _ in 0..3000 {
            let mut src = String::new();
            for _ in 0..(seed % 40) {
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                src.push_str(pieces[(seed % pieces.len() as u64) as usize]);
                src.push(' ');
            }
            let _ = super::parse_module("M", &src);
        }
    }
}

pub(crate) fn audit_project_module(m: &mut ModuleAst, source: &str, external: &std::collections::BTreeMap<String, String>) -> PResult<()> {
    let (source, _) = attributes(source)?;
    let tokens = lex(&source)?;
    let mut decls = m.type_declarations.clone();
    for (name, ty) in external {
        decls.entry((String::new(), name.clone())).or_insert_with(|| ty.clone());
    }
    typechars::audit(m, &tokens, &decls, true)
}
