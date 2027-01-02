//! Read-only project symbols from the existing parser. Never runs macros or loads libraries.
use super::{
    Program,
    ast::{Line, Param, ProcKind, Stmt, VarDecl},
};
use serde_json::{Value as Json, json};
fn short(s: &str) -> String {
    s.chars().take(255).collect()
}
fn params(ps: &[Param]) -> String {
    let mut s = String::new();
    for (i, p) in ps.iter().take(32).enumerate() {
        if i > 0 {
            s.push_str(", ");
        }
        if p.optional {
            s.push_str("Optional ");
        }
        if p.param_array {
            s.push_str("ParamArray ");
        } else {
            s.push_str(if p.by_val { "ByVal " } else { "ByRef " });
        }
        s.push_str(&short(&p.name));
        if p.array {
            s.push_str("()");
        }
        s.push_str(" As ");
        s.push_str(&short(p.ty.as_deref().unwrap_or("Variant")));
        if s.len() > 768 {
            let mut end = 768;
            while !s.is_char_boundary(end) {
                end -= 1;
            }
            s.truncate(end);
            s.push('…');
            break;
        }
    }
    if ps.len() > 32 {
        s.push_str(", …");
    }
    s
}
struct Symbols {
    rows: Vec<Json>,
    limit: usize,
    truncated: bool,
}
impl Symbols {
    fn add(&mut self, name: &str, kind: &str, ty: &str, scope: &str, (line, public): (u32, bool), signature: String) {
        if self.rows.len() >= self.limit {
            self.truncated = true;
            return;
        }
        self.rows.push(json!({"name":short(name),"kind":kind,"type":short(ty),"scope":short(scope),"line":line,"public":public,"signature":signature.chars().take(1024).collect::<String>()}));
    }
    fn var(&mut self, v: &VarDecl, kind: &str, scope: &str, line: u32, public: bool) {
        let ty = v.ty.as_deref().unwrap_or("Variant");
        let signature = format!("{}{} As {}{}", short(&v.name), if v.dims.is_some() { "()" } else { "" }, if v.new_object { "New " } else { "" }, short(ty));
        self.add(&v.name, kind, ty, scope, (line, public), signature);
    }
    fn locals(&mut self, lines: &[Line], scope: &str, depth: usize) {
        if depth > 64 {
            self.truncated = true;
            return;
        }
        for l in lines {
            if self.rows.len() >= self.limit {
                self.truncated = true;
                break;
            }
            match &l.stmt {
                Stmt::Dim(vars) | Stmt::Static(vars) => {
                    for v in vars {
                        self.var(v, "local", scope, l.line, false);
                    }
                }
                Stmt::Const(cs) => {
                    for (n, _) in cs {
                        self.add(n, "local-constant", "Variant", scope, (l.line, false), format!("Const {}", short(n)));
                    }
                }
                Stmt::If { branches, otherwise } => {
                    for (_, b) in branches {
                        self.locals(b, scope, depth + 1);
                    }
                    if let Some(b) = otherwise {
                        self.locals(b, scope, depth + 1);
                    }
                }
                Stmt::Select { cases, otherwise, .. } => {
                    for (_, b) in cases {
                        self.locals(b, scope, depth + 1);
                    }
                    if let Some(b) = otherwise {
                        self.locals(b, scope, depth + 1);
                    }
                }
                Stmt::For { body, .. } | Stmt::ForEach { body, .. } | Stmt::Do { body, .. } | Stmt::While { body, .. } | Stmt::With { body, .. } => {
                    self.locals(body, scope, depth + 1)
                }
                _ => {}
            }
        }
    }
}
impl Program {
    pub fn editor_symbols(&self, name: &str, budget: &mut usize) -> Json {
        let Some(m) = self.modules.iter().find(|m| m.name.eq_ignore_ascii_case(name)) else {
            return json!({"symbols":[],"symbolsTruncated":false});
        };
        let mut out = Symbols { rows: Vec::new(), limit: (*budget).min(1024), truncated: false };
        for p in &m.procs {
            let kind = match p.kind {
                ProcKind::Sub => "Sub",
                ProcKind::Function => "Function",
                ProcKind::PropertyGet => "Property Get",
                ProcKind::PropertyLet => "Property Let",
                ProcKind::PropertySet => "Property Set",
            };
            let ty = p.ret_ty.as_deref().unwrap_or(if p.kind == ProcKind::Function || p.kind == ProcKind::PropertyGet { "Variant" } else { "" });
            out.add(
                &p.name,
                kind,
                ty,
                "",
                (p.line, p.public),
                format!("{kind} {}({}){}", short(&p.name), params(&p.params), if ty.is_empty() { String::new() } else { format!(" As {}", short(ty)) }),
            );
            for q in &p.params {
                out.add(
                    &q.name,
                    "parameter",
                    q.ty.as_deref().unwrap_or("Variant"),
                    &p.name,
                    (p.line, false),
                    format!("{} As {}", short(&q.name), short(q.ty.as_deref().unwrap_or("Variant"))),
                );
            }
            out.locals(&p.body, &p.name, 0);
        }
        for (v, public) in &m.vars {
            out.var(v, "variable", "", 0, *public);
        }
        for (n, _, public) in &m.consts {
            out.add(n, "constant", "Variant", "", (0, *public), format!("Const {}", short(n)));
        }
        for r in &m.records {
            out.add(&r.name, "Type", &r.name, "", (0, r.public), format!("Type {}", short(&r.name)));
            for f in &r.fields {
                out.var(f, "field", &r.name, 0, r.public);
            }
        }
        for (n, public, members) in &m.enums {
            out.add(n, "Enum", n, "", (0, *public), format!("Enum {}", short(n)));
            for member in members {
                out.add(member, "enum-member", n, "", (0, *public), format!("{}.{}", short(n), short(member)));
            }
        }
        for (n, ps) in &m.events {
            out.add(n, "Event", "", "", (0, true), format!("Event {}({})", short(n), params(ps)));
        }
        for d in &m.declares {
            out.add(&d.name, "Declare", d.ret_ty.as_deref().unwrap_or(""), "", (0, d.public), format!("Declare {}({})", short(&d.name), params(&d.params)));
        }
        *budget = budget.saturating_sub(out.rows.len());
        json!({"symbols":out.rows,"symbolsTruncated":out.truncated,"symbolsVersion":1})
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn project_metadata_is_typed_scoped_bounded_and_never_runs_code() {
        let p=Program::new(&[("Data".into(),"Public Type Client\nAmount As Double\nEnd Type\nPublic Sub Main(ByVal name As String)\nDim total As Double\nIf True Then\nDim nested As Long\nEnd If\nRange(\"A1\").Value=999\nEnd Sub".into())]);
        let rows = p.editor_symbols("Data", &mut 2048);
        let symbols = rows["symbols"].as_array().unwrap();
        assert!(symbols.iter().any(|s| s["name"] == "Main" && s["signature"].as_str().unwrap().contains("ByVal name As String")));
        assert!(symbols.iter().any(|s| s["name"] == "nested" && s["scope"] == "Main" && s["line"] == 7));
        assert!(symbols.iter().any(|s| s["name"] == "Amount" && s["scope"] == "Client" && s["type"] == "Double"));
        let mut limit = 2;
        let short = p.editor_symbols("Data", &mut limit);
        assert_eq!(limit, 0);
        assert_eq!(short["symbols"].as_array().unwrap().len(), 2);
        assert_eq!(short["symbolsTruncated"], true);
    }
}
