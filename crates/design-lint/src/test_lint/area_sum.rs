//! `geometry/area-from-origin`: a polygon's area summed from the cross products of its points, which are measured from
//! the origin.
//!
//! The products of a small polygon far from the origin are much larger than its area, so their rounding hides it.

use proc_macro2::Span;
use quote::ToTokens;
use syn::punctuated::Punctuated;
use syn::spanned::Spanned as _;
use syn::visit::{self, Visit};
use syn::{
    Arm, BinOp, Block, Expr, ExprAssign, ExprBinary, ExprClosure, ExprForLoop, ExprIndex, ExprLet, ExprMethodCall, Ident, Item, Lit, Local, Member,
    Pat, Stmt, Token, UnOp,
};

use super::shipped::{bare, bodies, bound_names};
use super::{AREA_FROM_ORIGIN, Words, finding, for_tests};
use crate::report::Finding;
use crate::time_bounds::stmt_attrs;

/// How many locals in a row are followed to the code that they hold.
const DEPTH: usize = 8;

/// The iterators whose items hold neighboring points.
const WINDOWS: [&str; 4] = ["array_windows", "circular_tuple_windows", "tuple_windows", "windows"];

/// Whether the file can hold a finding.
pub(super) fn applies(src: &str) -> bool {
    ["cross(", "perp_dot(", ".x", ".0", "[0]"].iter().any(|point| src.contains(point))
}

/// The findings of a file that ships.
pub(super) fn check(tree: &syn::File) -> Vec<Finding> {
    let mut sums = Sums { names: Vec::new(), findings: Vec::new() };
    for body in bodies(tree) {
        sums.visit_block(body.block);
    }
    sums.findings
}

/// What a name holds.
#[derive(Clone, Copy)]
enum Bound<'ast> {
    /// The value of the code.
    Value(&'ast Expr),
    /// An item of the iterator that the code makes.
    Item(&'ast Expr),
    /// A part of the value of the code, or of an item of the iterator that it makes.
    Part(&'ast Expr),
    Unknown,
}

/// What becomes of the result of a closure.
#[derive(Clone, Copy)]
enum Outcome {
    /// It is a term of a sum.
    Term,
    /// It is the sum of the closure's first input and a term, as in a `fold`.
    Sum,
    Other,
}

struct Sums<'ast> {
    /// The names around the current code, the innermost last.
    names: Vec<(&'ast Ident, Bound<'ast>)>,
    findings: Vec<Finding>,
}

impl<'ast> Sums<'ast> {
    fn bind(&mut self, pat: &'ast Pat, value: Bound<'ast>) {
        match pat {
            Pat::Ident(p) if p.subpat.is_none() => self.names.push((&p.ident, value)),
            Pat::Type(p) => self.bind(&p.pat, value),
            Pat::Reference(p) => self.bind(&p.pat, value),
            Pat::Paren(p) => self.bind(&p.pat, value),
            Pat::Tuple(p) => self.bind_parts(&p.elems, value),
            Pat::Slice(p) => self.bind_parts(&p.elems, value),
            _ => self.names.extend(bound_names(pat).into_iter().map(|name| (name, Bound::Unknown))),
        }
    }

    fn bind_parts(&mut self, parts: &'ast Punctuated<Pat, Token![,]>, value: Bound<'ast>) {
        let values = match value {
            Bound::Value(e) => match bare(e) {
                Expr::Tuple(e) => Some(&e.elems),
                Expr::Array(e) => Some(&e.elems),
                _ => None,
            },
            _ => None,
        };
        if let Some(values) = values.filter(|values| values.len() == parts.len()) {
            for (part, value) in parts.iter().zip(values) {
                self.bind(part, Bound::Value(value));
            }
            return;
        }
        let part = match value {
            Bound::Value(e) | Bound::Item(e) | Bound::Part(e) => Bound::Part(e),
            Bound::Unknown => Bound::Unknown,
        };
        for pat in parts {
            self.bind(pat, part);
        }
    }

    /// What the name `expr` holds, when it is the name of a local.
    fn bound(&self, expr: &Expr) -> Option<Bound<'ast>> {
        let Expr::Path(e) = expr else { return None };
        let name = e.path.get_ident()?;
        self.names.iter().rev().find(|(bound, _)| *bound == name).map(|(_, value)| *value)
    }

    /// The code of a point: `points[i]` for a local that holds it.
    fn point(&self, expr: &'ast Expr) -> &'ast Expr {
        let mut expr = plain(expr);
        for _ in 0..DEPTH {
            let Some(Bound::Value(value)) = self.bound(expr) else { break };
            expr = plain(value);
        }
        expr
    }

    /// Reads a chain of calls from its last one. `summed`: a later call adds up the items that `e` gives.
    fn method(&mut self, e: &'ast ExprMethodCall, summed: bool) {
        /// The calls that give back items they get.
        const KEEP: [&str; 9] = ["chain", "filter", "fuse", "inspect", "rev", "skip", "skip_while", "take", "take_while"];
        let folds = e.method == "fold";
        let feeds = e.method == "sum" || summed && KEEP.iter().any(|name| e.method == name) || folds && e.args.iter().any(adds_items);
        match bare(&e.receiver) {
            Expr::MethodCall(inner) => self.method(inner, feeds),
            receiver => self.visit_expr(receiver),
        }
        let result = if folds {
            Outcome::Sum
        } else if summed && (e.method == "map" || e.method == "filter_map") {
            Outcome::Term
        } else {
            Outcome::Other
        };
        for arg in &e.args {
            match arg {
                Expr::Closure(closure) => self.closure(closure, Bound::Item(&e.receiver), result),
                _ => self.visit_expr(arg),
            }
        }
    }

    /// Reads a closure that gets `item`, after the sum when its result is the sum.
    fn closure(&mut self, closure: &'ast ExprClosure, item: Bound<'ast>, result: Outcome) {
        let outer = self.names.len();
        let mut inputs = closure.inputs.iter();
        let sum = if matches!(result, Outcome::Sum) && closure.inputs.len() == 2 { inputs.next() } else { None };
        let item = if inputs.len() == 1 { item } else { Bound::Unknown };
        if let Some(sum) = sum {
            self.bind(sum, Bound::Unknown);
        }
        for input in inputs {
            self.bind(input, item);
        }
        let value = if let Expr::Block(body) = &*closure.body {
            for stmt in &body.block.stmts {
                self.visit_stmt(stmt);
            }
            match body.block.stmts.last() {
                Some(Stmt::Expr(value, None)) => Some(value),
                _ => None,
            }
        } else {
            self.visit_expr(&closure.body);
            Some(&*closure.body)
        };
        match (result, value, sum) {
            (Outcome::Term, Some(term), _) => self.judge(term),
            (Outcome::Sum, Some(value), Some(sum)) => self.added(value, |part| is_name(part, sum)),
            _ => {}
        }
        self.names.truncate(outer);
    }

    /// Judges what `value` adds to a sum, or takes from it. `is_sum`: whether code is the sum so far.
    fn added(&mut self, value: &'ast Expr, is_sum: impl Fn(&Expr) -> bool) {
        let Expr::Binary(e) = bare(value) else { return };
        match e.op {
            BinOp::Add(_) if is_sum(&e.right) => self.judge(&e.left),
            BinOp::Add(_) | BinOp::Sub(_) if is_sum(&e.left) => self.judge(&e.right),
            // `sum + a.x * b.y - b.x * a.y` subtracts the second product from the sum with the first one.
            BinOp::Sub(_) => {
                if let Expr::Binary(first) = bare(&e.left)
                    && matches!(first.op, BinOp::Add(_))
                    && is_sum(&first.left)
                    && let Some((a, b)) = cross_product(&first.right, &e.right)
                {
                    self.judge_points(a, b, value.span());
                }
            }
            _ => {}
        }
    }

    /// Reports `term`, which code adds to a sum, when it is the cross product of two neighboring points.
    fn judge(&mut self, term: &'ast Expr) {
        if let Some((a, b)) = self.crossed(term) {
            self.judge_points(a, b, term.span());
        }
    }

    /// Reports a term of a sum, the cross product of `a` and `b`, when they are neighboring points.
    fn judge_points(&mut self, a: &'ast Expr, b: &'ast Expr, term: Span) {
        if !self.is_relative(a) && !self.is_relative(b) && self.are_neighbors(a, b, DEPTH) {
            self.report(term);
        }
    }

    fn report(&mut self, span: Span) {
        self.findings.push(finding(
            AREA_FROM_ORIGIN,
            span,
            "this area is measured from the origin, so the area of a small shape far from it is lost in rounding; measure from the first point, \
             as in `(a - first).cross(b - first)`, take the cross product of a quad's diagonals, or call `craft_geom::signed_area`"
                .to_owned(),
        ));
    }

    /// The points whose cross product `term` is.
    fn crossed(&self, term: &'ast Expr) -> Option<(&'ast Expr, &'ast Expr)> {
        let mut term = bare(term);
        for _ in 0..DEPTH {
            let inner = match term {
                Expr::Cast(e) => &*e.expr,
                Expr::Unary(e) if matches!(e.op, UnOp::Neg(_)) => &*e.expr,
                Expr::Binary(e) => match e.op {
                    BinOp::Mul(_) | BinOp::Div(_) if matches!(*e.right, Expr::Lit(_)) => &*e.left,
                    BinOp::Mul(_) if matches!(*e.left, Expr::Lit(_)) => &*e.right,
                    BinOp::Sub(_) => return cross_product(&e.left, &e.right),
                    _ => return None,
                },
                // `Some(term)` in a `filter_map`.
                Expr::Call(e) if matches!(&*e.func, Expr::Path(function) if function.path.is_ident("Some")) => e.args.first()?,
                Expr::MethodCall(e) if (e.method == "cross" || e.method == "perp_dot") && e.args.len() == 1 => {
                    return Some((&*e.receiver, e.args.first()?));
                }
                Expr::Path(_) => match self.bound(term) {
                    Some(Bound::Value(value)) => value,
                    _ => return None,
                },
                _ => return None,
            };
            term = bare(inner);
        }
        None
    }

    /// Whether a point is a difference, or comes from code that makes differences.
    fn is_relative(&self, point: &'ast Expr) -> bool {
        let mut code = plain(point);
        for _ in 0..DEPTH {
            if subtracts(code) {
                return true;
            }
            let inner = match (self.bound(code), code) {
                (Some(Bound::Value(e) | Bound::Item(e) | Bound::Part(e)), _) => e,
                (_, Expr::Index(e)) => &*e.expr,
                (_, Expr::Field(e)) => &*e.base,
                (_, Expr::Call(e)) => &*e.func,
                (_, Expr::MethodCall(e)) => &*e.receiver,
                _ => return false,
            };
            code = plain(inner);
        }
        false
    }

    /// Whether the code takes `a` and `b` from two places of one list that are next to each other. `depth` is how many
    /// fields around them are still read.
    fn are_neighbors(&self, a: &'ast Expr, b: &'ast Expr, depth: usize) -> bool {
        let (a, b) = (self.point(a), self.point(b));
        match (a, b) {
            (Expr::Field(a), Expr::Field(b)) => depth > 0 && a.member == b.member && self.are_neighbors(&a.base, &b.base, depth - 1),
            (Expr::Index(a), Expr::Index(b)) => same(&a.expr, &b.expr) && (is_step(&a.index, &b.index) || self.is_window(&a.expr)),
            (Expr::Call(a), Expr::Call(b)) => {
                a.args.len() == 1 && b.args.len() == 1 && same(&a.func, &b.func) && a.args.iter().zip(&b.args).all(|(a, b)| is_step(a, b))
            }
            (Expr::Path(_), Expr::Path(_)) => {
                matches!((self.bound(a), self.bound(b)), (Some(Bound::Part(a)), Some(Bound::Part(b))) if std::ptr::eq(a, b) && self.gives_pairs(a))
            }
            (Expr::Path(_), Expr::Index(other)) => self.is_beside(a, other),
            (Expr::Index(other), Expr::Path(_)) => self.is_beside(b, other),
            _ => false,
        }
    }

    /// Whether `name` is an item of `points.iter().enumerate()`, and `other` is `points[(i + 1) % n]`.
    fn is_beside(&self, name: &'ast Expr, other: &'ast ExprIndex) -> bool {
        let Some(Bound::Part(items)) = self.bound(name) else { return false };
        has_one(&other.index) && methods(items).any(|e| e.method == "enumerate") && same(self.list(items), self.list(&other.expr))
    }

    /// Whether `expr` is an item of `windows(2)`.
    fn is_window(&self, expr: &'ast Expr) -> bool {
        matches!(self.bound(self.point(expr)), Some(Bound::Item(items)) if methods(items).any(|e| WINDOWS.iter().any(|name| e.method == name)))
    }

    /// Whether the items of `items` hold neighboring points: windows, or a list zipped with itself. `items` can also be
    /// one window.
    fn gives_pairs(&self, items: &'ast Expr) -> bool {
        self.is_window(items)
            || methods(items).any(|e| {
                let zipped = e.args.first().filter(|_| e.method == "zip");
                WINDOWS.iter().any(|name| e.method == name) || zipped.is_some_and(|with| same(self.list(&e.receiver), self.list(with)))
            })
    }

    /// The list that an iterator walks.
    fn list(&self, items: &'ast Expr) -> &'ast Expr {
        let mut items = bare(items);
        for _ in 0..DEPTH {
            let inner = match items {
                Expr::MethodCall(e) => &*e.receiver,
                Expr::Index(e) if matches!(*e.index, Expr::Range(_)) => &*e.expr,
                _ => match self.bound(items) {
                    Some(Bound::Value(value)) => value,
                    _ => break,
                },
            };
            items = bare(inner);
        }
        items
    }
}

impl<'ast> Visit<'ast> for Sums<'ast> {
    // A function inside this one is read on its own.
    fn visit_item(&mut self, _: &'ast Item) {}

    fn visit_stmt(&mut self, stmt: &'ast Stmt) {
        if !for_tests(stmt_attrs(stmt)) {
            visit::visit_stmt(self, stmt);
        }
    }

    fn visit_block(&mut self, block: &'ast Block) {
        let outer = self.names.len();
        visit::visit_block(self, block);
        self.names.truncate(outer);
    }

    fn visit_local(&mut self, local: &'ast Local) {
        visit::visit_local(self, local);
        self.bind(&local.pat, local.init.as_ref().map_or(Bound::Unknown, |init| Bound::Value(&init.expr)));
    }

    fn visit_expr_let(&mut self, e: &'ast ExprLet) {
        self.visit_expr(&e.expr);
        self.bind(&e.pat, Bound::Unknown);
    }

    fn visit_arm(&mut self, arm: &'ast Arm) {
        let outer = self.names.len();
        self.bind(&arm.pat, Bound::Unknown);
        visit::visit_arm(self, arm);
        self.names.truncate(outer);
    }

    fn visit_expr_for_loop(&mut self, e: &'ast ExprForLoop) {
        self.visit_expr(&e.expr);
        let outer = self.names.len();
        self.bind(&e.pat, Bound::Item(&e.expr));
        self.visit_block(&e.body);
        self.names.truncate(outer);
    }

    fn visit_expr_closure(&mut self, e: &'ast ExprClosure) {
        self.closure(e, Bound::Unknown, Outcome::Other);
    }

    // `area = area + term`.
    fn visit_expr_assign(&mut self, e: &'ast ExprAssign) {
        self.added(&e.right, |part| same(bare(part), &e.left));
        visit::visit_expr_assign(self, e);
    }

    fn visit_expr_method_call(&mut self, e: &'ast ExprMethodCall) {
        self.method(e, false);
    }

    fn visit_expr_binary(&mut self, e: &'ast ExprBinary) {
        if matches!(e.op, BinOp::AddAssign(_) | BinOp::SubAssign(_)) {
            self.judge(&e.right);
        }
        visit::visit_expr_binary(self, e);
    }
}

/// `expr` without the conversions around it that keep the point.
fn plain(expr: &Expr) -> &Expr {
    const KEEP: [&str; 10] = ["as_dvec2", "as_vec2", "clone", "cloned", "copied", "expect", "into", "to_point", "to_vec2", "unwrap"];
    let mut expr = bare(expr);
    while let Expr::MethodCall(e) = expr
        && KEEP.iter().any(|name| e.method == name)
    {
        expr = bare(&e.receiver);
    }
    expr
}

/// The method calls of a chain, from the last one.
fn methods(mut expr: &Expr) -> impl Iterator<Item = &ExprMethodCall> {
    std::iter::from_fn(move || {
        let Expr::MethodCall(e) = bare(expr) else { return None };
        expr = &e.receiver;
        Some(e)
    })
}

/// Whether two pieces of code are written the same way.
fn same(a: &impl ToTokens, b: &impl ToTokens) -> bool {
    a.to_token_stream().to_string() == b.to_token_stream().to_string()
}

/// Whether `a` and `b` are places one apart, such as `i` and `(i + 1) % n`.
fn is_step(a: &Expr, b: &Expr) -> bool {
    let (words_a, words_b) = (Words::of(a.to_token_stream()), Words::of(b.to_token_stream()));
    !same(a, b) && (has_one(a) || has_one(b)) && !words_a.idents.is_disjoint(&words_b.idents)
}

/// Whether the code has the number 1.
fn has_one(code: &Expr) -> bool {
    code.to_token_stream().to_string().split(|c: char| !c.is_alphanumeric()).any(|word| word == "1")
}

/// Whether the code subtracts something other than a number, not counting the places of lists.
fn subtracts(code: &Expr) -> bool {
    struct Subtracts(bool);
    impl<'ast> Visit<'ast> for Subtracts {
        fn visit_expr_index(&mut self, e: &'ast ExprIndex) {
            self.visit_expr(&e.expr);
        }

        fn visit_expr_binary(&mut self, e: &'ast ExprBinary) {
            self.0 |= matches!(e.op, BinOp::Sub(_)) && !matches!(*e.right, Expr::Lit(_));
            visit::visit_expr_binary(self, e);
        }
    }
    let mut found = Subtracts(false);
    found.visit_expr(code);
    found.0
}

/// Whether `code` is the name that `pat` binds.
fn is_name(code: &Expr, pat: &Pat) -> bool {
    matches!((bare(code), pat), (Expr::Path(e), Pat::Ident(p)) if e.path.get_ident() == Some(&p.ident))
}

/// Whether the closure or function given to a `fold` adds up the items that it gets.
fn adds_items(folder: &Expr) -> bool {
    match folder {
        Expr::Path(e) => e.path.segments.last().is_some_and(|name| name.ident == "add"),
        Expr::Closure(e) => {
            let mut inputs = e.inputs.iter();
            let (Some(sum), Some(item), Expr::Binary(body)) = (inputs.next(), inputs.next(), bare(&e.body)) else { return false };
            let adds = |sum_part: &Expr, item_part: &Expr| is_name(sum_part, sum) && is_name(item_part, item);
            matches!(body.op, BinOp::Add(_)) && (adds(&body.left, &body.right) || adds(&body.right, &body.left))
        }
        _ => false,
    }
}

/// The points `a` and `b` of `a.x * b.y - b.x * a.y`, which is `left - right`, with the factors in any order.
fn cross_product<'a>(left: &'a Expr, right: &'a Expr) -> Option<(&'a Expr, &'a Expr)> {
    let ((a, b), (c, d)) = (factors(left)?, factors(right)?);
    (same(a, d) && same(b, c) && !same(a, b)).then_some((a, b))
}

/// The point whose first coordinate and the one whose second coordinate a product multiplies.
fn factors(product: &Expr) -> Option<(&Expr, &Expr)> {
    let Expr::Binary(e) = bare(product) else { return None };
    if !matches!(e.op, BinOp::Mul(_)) {
        return None;
    }
    match (coordinate(&e.left)?, coordinate(&e.right)?) {
        ((a, 0), (b, 1)) | ((b, 1), (a, 0)) => Some((a, b)),
        _ => None,
    }
}

/// The point of `p.x`, `p.0` or `p[0]`, and which coordinate of it that is.
fn coordinate(expr: &Expr) -> Option<(&Expr, u32)> {
    match bare(expr) {
        Expr::Field(e) => {
            let axis = match &e.member {
                Member::Named(name) if name == "x" => 0,
                Member::Named(name) if name == "y" => 1,
                Member::Named(_) => return None,
                Member::Unnamed(place) => place.index,
            };
            Some((plain(&e.base), axis))
        }
        Expr::Index(e) => match bare(&e.index) {
            Expr::Lit(place) => match &place.lit {
                Lit::Int(place) => Some((plain(&e.expr), place.base10_parse().ok()?)),
                _ => None,
            },
            _ => None,
        },
        _ => None,
    }
}
