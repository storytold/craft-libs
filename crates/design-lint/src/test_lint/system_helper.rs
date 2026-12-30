//! `test/system-helper`: a helper of tests that only the tests of some systems use.
//!
//! A private function or constant that only `#[cfg(unix)]` tests name is dead code in the test build of Windows. The lint
//! job of the system at hand says nothing, and the one of the other system fails.
//!
//! The rule goes by names within one file. A field, a method or a local of the helper's name counts as a use, and so does
//! the name in a macro, in a string that a macro gets, and in an attribute. A module in another file can use everything
//! that the file has.

use std::collections::{HashMap, HashSet};

use quote::ToTokens as _;
use syn::visit::{self, Visit};
use syn::{Arm, Attribute, Expr, ExprPath, Field, FieldValue, ImplItem, Item, Macro, PatIdent, Stmt, TraitItem, Visibility};

use super::{SYSTEM_HELPER, Words, evaluated_macro_args, finding, is_test_code, is_test_fn};
use crate::report::Finding;
use crate::systems::{System, Systems};
use crate::time_bounds::{expr_attrs, item_attrs, stmt_attrs};

/// The attributes that a helper can have. Another one, such as `#[unsafe(no_mangle)]`, can use the item itself.
const PLAIN: [&str; 8] = ["allow", "cfg", "cold", "doc", "inline", "must_use", "track_caller", "warn"];

/// The systems, with their names in a message.
const SYSTEMS: [(System, &str); 3] = [(System::Windows, "Windows"), (System::MacOs, "macOS"), (System::Unix, "Linux and the other Unix systems")];

/// The findings of a file that the test builds of `systems` compile. `test`: the whole file is test code.
pub(super) fn check(tree: &syn::File, test: bool, systems: Systems) -> Vec<Finding> {
    let here = systems.under_tests(&tree.attrs);
    let mut helpers = Helpers {
        test,
        here,
        allowed: allows_dead_code(&tree.attrs),
        found: Vec::new(),
        modules: vec![0],
        next_module: 1,
        places: HashMap::new(),
        ambiguous: HashSet::new(),
    };
    helpers.visit_file(tree);
    let Helpers { found: mut helpers, ambiguous, .. } = helpers;
    helpers.retain(|helper| !ambiguous.contains(&helper.name.to_string()));
    if helpers.is_empty() {
        return Vec::new();
    }
    let names = helpers.iter().map(|helper| helper.name.to_string()).collect();
    let mut uses = Uses { names, here, inside: None, found: Vec::new(), named: HashSet::new(), everything: Systems::NONE };
    uses.visit_file(tree);
    let reached = uses.reached();
    let unused = helpers.iter().filter_map(|helper| {
        let name = helper.name.to_string();
        let by = *reached.get(&name)?;
        // The compiler says on every system that nothing uses a helper.
        let used = uses.named.contains(&name) && SYSTEMS.iter().any(|(system, _)| helper.systems.has(*system) && by.has(*system));
        let missing: Vec<&str> =
            SYSTEMS.iter().filter(|(system, _)| helper.systems.has(*system) && !by.has(*system)).map(|(_, name)| *name).collect();
        (used && !missing.is_empty()).then(|| {
            let message = format!(
                "only code under a `cfg` for other systems uses `{}`, so it is dead code in the test build for {}, where the lint job refuses \
                 it; give it the `cfg` of the code that uses it",
                helper.name,
                missing.join(" and ")
            );
            finding(SYSTEM_HELPER, helper.name.span(), message)
        })
    });
    unused.collect()
}

fn allows_dead_code(attrs: &[Attribute]) -> bool {
    let levels = attrs.iter().filter(|attr| ["allow", "expect", "cfg_attr"].iter().any(|level| attr.path().is_ident(level)));
    levels.map(|attr| Words::of(attr.meta.to_token_stream())).any(|words| ["dead_code", "unused", "warnings"].iter().any(|lint| words.has(lint)))
}

/// A private function, constant or static of test code.
struct Helper {
    name: syn::Ident,
    /// The systems that compile it.
    systems: Systems,
}

struct Helpers {
    test: bool,
    here: Systems,
    /// Whether an attribute around the current item allows dead code.
    allowed: bool,
    found: Vec<Helper>,
    /// The modules around the current item, each by a number of its own.
    modules: Vec<usize>,
    next_module: usize,
    /// The module of each function, constant and static, tests included.
    places: HashMap<String, usize>,
    /// The names that two modules define, or that a local or a parameter has too.
    ambiguous: HashSet<String>,
}

impl Helpers {
    /// Runs a walk over what has the attributes `attrs` and is no item of its own.
    fn under(&mut self, attrs: &[Attribute], walk: impl FnOnce(&mut Self)) {
        let outer = (self.test, self.here, self.allowed);
        self.test |= is_test_code(attrs);
        self.here = self.here.under_tests(attrs);
        self.allowed |= allows_dead_code(attrs);
        walk(self);
        (self.test, self.here, self.allowed) = outer;
    }
}

impl<'ast> Visit<'ast> for Helpers {
    fn visit_item(&mut self, item: &'ast Item) {
        let attrs = item_attrs(item);
        let outer = (self.test, self.here, self.allowed);
        self.test |= is_test_code(attrs);
        self.here = self.here.under_tests(attrs);
        self.allowed |= allows_dead_code(attrs);
        let named = match item {
            Item::Fn(f) => Some((&f.vis, &f.sig.ident)),
            Item::Const(c) if c.ident != "_" => Some((&c.vis, &c.ident)),
            Item::Static(s) => Some((&s.vis, &s.ident)),
            _ => None,
        };
        // A test is no helper, and its name can still be that of one in another module.
        let plain = attrs.iter().all(|attr| PLAIN.iter().any(|name| attr.path().is_ident(name)));
        if let Some((Visibility::Inherited, name)) = named
            && self.test
            && !self.allowed
            && plain
            && !is_test_fn(attrs)
            && name != "main"
        {
            self.found.push(Helper { name: name.clone(), systems: self.here });
        }
        if let Some((_, name)) = named {
            let module = self.modules.last().copied().unwrap_or_default();
            let name = name.to_string();
            if *self.places.entry(name.clone()).or_insert(module) != module {
                self.ambiguous.insert(name);
            }
        }
        // The items in a function's body are apart from those around it, as in a module.
        let inner = matches!(item, Item::Mod(_) | Item::Fn(_));
        if inner {
            self.modules.push(self.next_module);
            self.next_module += 1;
        }
        visit::visit_item(self, item);
        if inner {
            self.modules.pop();
        }
        (self.test, self.here, self.allowed) = outer;
    }

    fn visit_pat_ident(&mut self, pat: &'ast PatIdent) {
        // A constant in a pattern looks the same as a new local, and its name does not.
        let name = pat.ident.to_string();
        if !name.contains(char::is_uppercase) {
            self.ambiguous.insert(name);
        }
        visit::visit_pat_ident(self, pat);
    }

    // A helper can stand in a block that is for one system.
    fn visit_impl_item(&mut self, item: &'ast ImplItem) {
        self.under(impl_item_attrs(item), |helpers| visit::visit_impl_item(helpers, item));
    }

    fn visit_trait_item(&mut self, item: &'ast TraitItem) {
        self.under(trait_item_attrs(item), |helpers| visit::visit_trait_item(helpers, item));
    }

    fn visit_stmt(&mut self, stmt: &'ast Stmt) {
        self.under(stmt_attrs(stmt), |helpers| visit::visit_stmt(helpers, stmt));
    }

    fn visit_expr(&mut self, e: &'ast Expr) {
        self.under(expr_attrs(e), |helpers| visit::visit_expr(helpers, e));
    }

    fn visit_arm(&mut self, arm: &'ast Arm) {
        self.under(&arm.attrs, |helpers| visit::visit_arm(helpers, arm));
    }

    fn visit_field(&mut self, field: &'ast Field) {
        self.under(&field.attrs, |helpers| visit::visit_field(helpers, field));
    }

    fn visit_field_value(&mut self, field: &'ast FieldValue) {
        self.under(&field.attrs, |helpers| visit::visit_field_value(helpers, field));
    }
}

fn impl_item_attrs(item: &ImplItem) -> &[Attribute] {
    match item {
        ImplItem::Const(i) => &i.attrs,
        ImplItem::Fn(i) => &i.attrs,
        ImplItem::Type(i) => &i.attrs,
        ImplItem::Macro(i) => &i.attrs,
        _ => &[],
    }
}

fn trait_item_attrs(item: &TraitItem) -> &[Attribute] {
    match item {
        TraitItem::Const(i) => &i.attrs,
        TraitItem::Fn(i) => &i.attrs,
        TraitItem::Type(i) => &i.attrs,
        TraitItem::Macro(i) => &i.attrs,
        _ => &[],
    }
}

/// Where a file names its helpers.
struct Uses {
    names: HashSet<String>,
    /// The systems that compile the current node.
    here: Systems,
    /// The helper around the current node.
    inside: Option<String>,
    /// Each use: the helper's name, the systems, and the helper that the use is in.
    found: Vec<(String, Systems, Option<String>)>,
    /// The helpers that an expression names by a path or a format string captures, not only a method, a field or a word in
    /// a macro.
    named: HashSet<String>,
    /// The systems that compile a module of another file, which can use every helper.
    everything: Systems,
}

impl Uses {
    fn under(&mut self, attrs: &[Attribute], walk: impl FnOnce(&mut Self)) {
        let outer = self.here;
        self.here = outer.under_tests(attrs);
        walk(self);
        self.here = outer;
    }

    fn name(&mut self, name: &str) {
        if self.names.contains(name) && self.inside.as_deref() != Some(name) {
            self.found.push((name.to_owned(), self.here, self.inside.clone()));
        }
    }

    fn words(&mut self, words: &Words) {
        words.idents.iter().for_each(|name| self.name(name));
        let in_strings = words.strings.iter().flat_map(|text| text.split(|c: char| !c.is_alphanumeric() && c != '_'));
        // The width in `{:0WIDTH$}` comes after the flag for zeros.
        in_strings.for_each(|name| self.name(name.trim_start_matches(|c: char| c.is_ascii_digit())));
    }

    /// The systems whose test build uses each helper. A use in another helper counts where that one is used, so helpers that
    /// only use one another are used nowhere.
    fn reached(&self) -> HashMap<String, Systems> {
        let mut reached: HashMap<String, Systems> = self.names.iter().map(|name| (name.clone(), Systems::NONE)).collect();
        // Each round gives a system to a helper or is the last one.
        loop {
            let mut next: HashMap<String, Systems> = self.names.iter().map(|name| (name.clone(), self.everything)).collect();
            for (name, systems, inside) in &self.found {
                let around = inside.as_ref().and_then(|helper| reached.get(helper)).copied().unwrap_or_default();
                if let Some(by) = next.get_mut(name) {
                    *by = by.or(systems.and(around));
                }
            }
            if next == reached {
                return reached;
            }
            reached = next;
        }
    }
}

impl<'ast> Visit<'ast> for Uses {
    fn visit_item(&mut self, item: &'ast Item) {
        let name = match item {
            Item::Fn(f) => Some(&f.sig.ident),
            Item::Const(c) => Some(&c.ident),
            Item::Static(s) => Some(&s.ident),
            _ => None,
        };
        let helper = name.map(ToString::to_string).filter(|name| self.names.contains(name));
        self.under(item_attrs(item), |uses| {
            if matches!(item, Item::Mod(module) if module.content.is_none()) {
                uses.everything = uses.everything.or(uses.here);
            }
            let outer = uses.inside.clone();
            uses.inside = helper.or_else(|| outer.clone());
            visit::visit_item(uses, item);
            uses.inside = outer;
        });
    }

    fn visit_ident(&mut self, ident: &'ast syn::Ident) {
        self.name(&ident.to_string());
    }

    fn visit_attribute(&mut self, attr: &'ast Attribute) {
        // `#[serde(with = "helper")]`
        if !attr.path().is_ident("doc") {
            self.words(&Words::of(attr.meta.to_token_stream()));
        }
    }

    fn visit_macro(&mut self, mac: &'ast Macro) {
        if mac.path.is_ident("include") {
            self.everything = self.everything.or(self.here);
        }
        visit::visit_path(self, &mac.path);
        let words = Words::of(mac.tokens.clone());
        self.words(&words);
        // `format!("{LABEL}")`, and `format!("{:0WIDTH$}", 1)`
        let captures = words.strings.iter().flat_map(|text| text.split('{').skip(1).filter_map(|rest| rest.split(['}', ':']).next()));
        let widths = words.strings.iter().flat_map(|text| text.match_indices('$').map(|(at, _)| &text[..at])).filter_map(|before| {
            let width = before.rsplit(|c: char| !c.is_alphanumeric() && c != '_').next()?;
            Some(width.trim_start_matches(|c: char| c.is_ascii_digit()))
        });
        let captured = captures.chain(widths).filter(|name| self.names.contains(*name) && self.inside.as_deref() != Some(*name));
        self.named.extend(captured.map(str::to_owned));
        for arg in evaluated_macro_args(mac) {
            Uses::visit_expr(self, &arg);
        }
    }

    fn visit_expr_path(&mut self, e: &'ast ExprPath) {
        let name = e.path.segments.last().map(|name| name.ident.to_string());
        self.named.extend(name.filter(|name| self.names.contains(name) && self.inside.as_ref() != Some(name)));
        visit::visit_expr_path(self, e);
    }

    fn visit_impl_item(&mut self, item: &'ast ImplItem) {
        self.under(impl_item_attrs(item), |uses| visit::visit_impl_item(uses, item));
    }

    fn visit_trait_item(&mut self, item: &'ast TraitItem) {
        self.under(trait_item_attrs(item), |uses| visit::visit_trait_item(uses, item));
    }

    fn visit_stmt(&mut self, stmt: &'ast Stmt) {
        self.under(stmt_attrs(stmt), |uses| visit::visit_stmt(uses, stmt));
    }

    fn visit_expr(&mut self, e: &'ast Expr) {
        self.under(expr_attrs(e), |uses| visit::visit_expr(uses, e));
    }

    fn visit_arm(&mut self, arm: &'ast Arm) {
        self.under(&arm.attrs, |uses| visit::visit_arm(uses, arm));
    }

    fn visit_field(&mut self, field: &'ast Field) {
        self.under(&field.attrs, |uses| visit::visit_field(uses, field));
    }

    fn visit_field_value(&mut self, field: &'ast FieldValue) {
        self.under(&field.attrs, |uses| visit::visit_field_value(uses, field));
    }
}
