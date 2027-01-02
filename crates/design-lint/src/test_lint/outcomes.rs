//! `test/lost-error` and `test/either-outcome`: assertions of a `Result` that drop the error text, or that hold for a
//! success and for a failure.

use quote::ToTokens;
use syn::spanned::Spanned as _;
use syn::visit::{self, Visit};
use syn::{BinOp, Block, Expr, ExprMethodCall, ExprReference, Item, Lit, Macro, Pat, Path, Token};

use super::{EITHER_OUTCOME, LOST_ERROR, Words, evaluated_macro_args, finding, macro_args, peel};
use crate::report::Finding;

/// The findings of one function of test code, without those of the functions inside it.
pub(super) fn check(block: &Block) -> Vec<Finding> {
    let mut outcomes = Outcomes { findings: Vec::new() };
    outcomes.visit_block(block);
    outcomes.findings
}

struct Outcomes {
    findings: Vec<Finding>,
}

impl<'ast> Visit<'ast> for Outcomes {
    // The walk over the file visits nested items.
    fn visit_item(&mut self, _: &'ast Item) {}

    fn visit_macro(&mut self, mac: &'ast Macro) {
        let asserts = mac.path.segments.last().is_some_and(|s| s.ident == "assert" || s.ident == "debug_assert" || s.ident == "prop_assert");
        if asserts {
            self.assertion(mac);
        }
        evaluated_macro_args(mac).iter().for_each(|arg| self.visit_expr(arg));
    }
}

impl Outcomes {
    fn assertion(&mut self, mac: &Macro) {
        let args = macro_args(mac);
        let Some((condition, message)) = args.split_first() else { return };
        let conditions = operands(condition, |op| matches!(op, BinOp::And(_)));
        if conditions.iter().any(|condition| lost_error(condition, message)) {
            self.findings.push(finding(
                LOST_ERROR,
                mac.span(),
                "this assertion fails without saying what the error was; call `result.unwrap()`, or print the result in the message: \
                 `assert!(result.is_ok(), \"{result:?}\")`"
                    .to_owned(),
            ));
        }
        if conditions.iter().any(|condition| accepts_either(condition)) {
            self.findings.push(finding(
                EITHER_OUTCOME,
                mac.span(),
                "this assertion holds for a success and for a failure, so a wrong result passes; expect the one that the code gives here, \
                 as in `assert!(matches!(result, Err(Error::Limit)), \"{result:?}\")`"
                    .to_owned(),
            ));
        }
    }
}

/// The operands of a chain of the operator that `joins` names, or the whole expression.
pub(super) fn operands(expr: &Expr, joins: fn(&BinOp) -> bool) -> Vec<&Expr> {
    match peel(expr) {
        Expr::Binary(b) if joins(&b.op) => [&b.left, &b.right].into_iter().flat_map(|side| operands(side, joins)).collect(),
        expr => vec![expr],
    }
}

// --- test/lost-error ---

/// Whether a condition is `result.is_ok()` and `message` does not print the result.
fn lost_error(condition: &Expr, message: &[Expr]) -> bool {
    let Expr::MethodCall(call) = condition else { return false };
    call.method == "is_ok" && call.args.is_empty() && !is_panic_result(&call.receiver) && !prints(message, &call.receiver)
}

/// Whether an expression is the outcome of a thread or of `catch_unwind(..)`. The panic has printed its message by then,
/// and the error has no text.
fn is_panic_result(expr: &Expr) -> bool {
    match peel(expr) {
        Expr::MethodCall(e) => e.method == "join" && e.args.is_empty(),
        Expr::Call(e) => matches!(&*e.func, Expr::Path(p) if p.path.segments.last().is_some_and(|s| s.ident == "catch_unwind")),
        _ => false,
    }
}

/// Whether the arguments of a message print `result`: an argument that has it, as in `result.err()`, or a local that the
/// text captures, as in `{result:?}`, also when the result is a field of that local.
fn prints(message: &[Expr], result: &Expr) -> bool {
    let result = value(result);
    let local = local_of(result);
    let captured = match message.first() {
        Some(Expr::Lit(e)) => matches!((&e.lit, &local), (Lit::Str(text), Some(name)) if captures(&text.value(), name)),
        _ => false,
    };
    // `result.is_ok()` prints only `false`, and `result.ok()` only `None`.
    let drops_error = |arg: &&Expr| matches!(peel(arg), Expr::MethodCall(e) if e.method == "is_ok" || e.method == "is_err" || e.method == "ok");
    let mut args = message.iter().skip(1).filter(|arg| !drops_error(arg)).map(ToTokens::to_token_stream);
    captured
        || match (result, &local) {
            (Expr::Path(_), Some(name)) => args.any(|arg| Words::of(arg).has(name)),
            _ => {
                let text = result.to_token_stream().to_string();
                args.any(|arg| arg.to_string().contains(&text))
            }
        }
}

/// The local that an expression is, or is a field of.
fn local_of(expr: &Expr) -> Option<String> {
    match peel(expr) {
        Expr::Path(p) => p.path.get_ident().map(ToString::to_string),
        Expr::Field(f) => local_of(&f.base),
        _ => None,
    }
}

/// `expr` without references and the methods that borrow or copy it.
fn value(expr: &Expr) -> &Expr {
    match peel(expr) {
        Expr::MethodCall(e) if e.args.is_empty() && (e.method == "as_ref" || e.method == "as_mut" || e.method == "clone") => value(&e.receiver),
        expr => expr,
    }
}

/// Whether a format string prints the local `name`.
fn captures(text: &str, name: &str) -> bool {
    text.replace("{{", "").split('{').skip(1).any(|part| part.split(['}', ':']).next().is_some_and(|captured| captured.trim() == name))
}

// --- test/either-outcome ---

/// What an alternative of a condition accepts.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Accepts {
    /// `Ok(_)`.
    AnyOk,
    /// `Err(_)` or an error that a pattern names.
    Err,
    /// `Some(_)`.
    AnySome,
    None,
    /// `_`.
    All,
}

/// Whether a condition holds for any success and also for an error, or for every value.
fn accepts_either(condition: &Expr) -> bool {
    // What the alternatives accept of each value.
    let mut values: Vec<(Option<String>, Vec<Accepts>)> = Vec::new();
    for (value, accepted) in operands(condition, |op| matches!(op, BinOp::Or(_))).into_iter().filter_map(accepted) {
        match values.iter_mut().find(|(other, _)| value.is_some() && *other == value) {
            Some((_, all)) => all.extend(accepted),
            None => values.push((value, accepted)),
        }
    }
    values.iter().any(|(_, accepted)| {
        let accepts = |what: Accepts| accepted.contains(&what);
        accepts(Accepts::All) || (accepts(Accepts::AnyOk) && accepts(Accepts::Err)) || (accepts(Accepts::AnySome) && accepts(Accepts::None))
    })
}

/// The value that `result.is_ok()`, `matches!(result, ..)` and the like look at, and what they accept.
fn accepted(expr: &Expr) -> Option<(Option<String>, Vec<Accepts>)> {
    match expr {
        Expr::MethodCall(call) => Some((repeatable(&call.receiver), vec![accepted_by_method(call)?])),
        Expr::Macro(e) if e.mac.path.is_ident("matches") => {
            let (value, pat) = e.mac.parse_body_with(unguarded_match).ok()?;
            let mut accepted = Vec::new();
            add_accepted(&pat, &mut accepted);
            Some((repeatable(&value), accepted))
        }
        _ => None,
    }
}

/// The text of a value that is the same when it is written twice. A method such as `lines.next()` can give another one.
fn repeatable(value: &Expr) -> Option<String> {
    #[derive(Default)]
    struct Changes(bool);
    impl<'ast> Visit<'ast> for Changes {
        fn visit_expr_method_call(&mut self, _: &'ast ExprMethodCall) {
            self.0 = true;
        }
        fn visit_expr_reference(&mut self, e: &'ast ExprReference) {
            self.0 |= e.mutability.is_some();
            visit::visit_expr_reference(self, e);
        }
        fn visit_macro(&mut self, _: &'ast Macro) {
            self.0 = true;
        }
    }
    let mut changes = Changes::default();
    changes.visit_expr(value);
    (!changes.0).then(|| peel(value).to_token_stream().to_string())
}

fn accepted_by_method(call: &ExprMethodCall) -> Option<Accepts> {
    if !call.args.is_empty() {
        return None;
    }
    match call.method.to_string().as_str() {
        "is_ok" => Some(Accepts::AnyOk),
        "is_err" => Some(Accepts::Err),
        "is_some" => Some(Accepts::AnySome),
        "is_none" => Some(Accepts::None),
        _ => None,
    }
}

/// The value and the pattern of a `matches!(..)` without a guard.
fn unguarded_match(input: syn::parse::ParseStream) -> syn::Result<(Expr, Pat)> {
    let value = input.parse()?;
    input.parse::<Token![,]>()?;
    let pat = Pat::parse_multi_with_leading_vert(input)?;
    input.parse::<Option<Token![,]>>()?;
    // A guard is left over, and that is an error here.
    Ok((value, pat))
}

fn add_accepted(pat: &Pat, accepted: &mut Vec<Accepts>) {
    match pat {
        Pat::Or(or) => or.cases.iter().for_each(|case| add_accepted(case, accepted)),
        Pat::Paren(p) => add_accepted(&p.pat, accepted),
        Pat::Reference(r) => add_accepted(&r.pat, accepted),
        Pat::TupleStruct(p) => {
            let any = p.elems.iter().all(takes_all);
            match variant(&p.path).as_deref() {
                Some("Ok") if any => accepted.push(Accepts::AnyOk),
                Some("Err") => accepted.push(Accepts::Err),
                Some("Some") if any => accepted.push(Accepts::AnySome),
                _ => {}
            }
        }
        Pat::Ident(p) if p.ident == "None" => accepted.push(Accepts::None),
        Pat::Path(p) if variant(&p.path).as_deref() == Some("None") => accepted.push(Accepts::None),
        pat if takes_all(pat) => accepted.push(Accepts::All),
        _ => {}
    }
}

/// The name of a variant of `Result` or `Option`, not of another type such as `DialogResult::Ok`.
fn variant(path: &Path) -> Option<String> {
    let names: Vec<String> = path.segments.iter().map(|s| s.ident.to_string()).collect();
    match names.as_slice() {
        [name] => Some(name.clone()),
        [.., of, name] if of == "Result" || of == "Option" => Some(name.clone()),
        _ => None,
    }
}

/// Whether a pattern takes every value: `_`, `..`, a new local, or `()` and other tuples of them.
fn takes_all(pat: &Pat) -> bool {
    match pat {
        Pat::Wild(_) | Pat::Rest(_) => true,
        // A constant and a variant start with a capital letter.
        Pat::Ident(p) => p.subpat.as_ref().is_none_or(|(_, pat)| takes_all(pat)) && !p.ident.to_string().starts_with(char::is_uppercase),
        Pat::Tuple(p) => p.elems.iter().all(takes_all),
        Pat::Paren(p) => takes_all(&p.pat),
        Pat::Reference(p) => takes_all(&p.pat),
        _ => false,
    }
}
