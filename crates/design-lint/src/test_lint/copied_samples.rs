//! `image/copied-samples`: images made with a copy of the samples that a decoder or a conversion just filled.

use std::path::Path;

use syn::visit::{self, Visit};
use syn::{Arm, Expr, ExprPath, FieldValue, ImplItemConst, ImplItemFn, Item, Macro, Stmt, TraitItemConst, TraitItemFn};

use super::{COPIED_SAMPLES, crate_of, evaluated_macro_args, finding, for_tests};
use crate::report::Finding;
use crate::time_bounds::{expr_attrs, item_attrs, stmt_attrs};

/// The constructors of `craft_image_codecs::Image` that take a slice of samples and copy it.
const COPIES: [&str; 3] = ["from_u16", "from_f16", "from_f32"];

/// Whether the rule reads the file: the image readers, whose `Limits::max_alloc` counts the image once.
pub(super) fn applies(path: &Path) -> bool {
    ["crates/image-codecs", "crates/raster-codecs"].iter().any(|own| crate_of(path) == Path::new(own))
}

/// The findings of a file that ships.
pub(super) fn check(tree: &syn::File) -> Vec<Finding> {
    if for_tests(&tree.attrs) {
        return Vec::new();
    }
    let mut copies = Copies { findings: Vec::new() };
    copies.visit_file(tree);
    copies.findings
}

struct Copies {
    findings: Vec<Finding>,
}

impl<'ast> Visit<'ast> for Copies {
    fn visit_item(&mut self, item: &'ast Item) {
        if !for_tests(item_attrs(item)) {
            visit::visit_item(self, item);
        }
    }

    fn visit_impl_item_fn(&mut self, f: &'ast ImplItemFn) {
        if !for_tests(&f.attrs) {
            visit::visit_impl_item_fn(self, f);
        }
    }

    fn visit_trait_item_fn(&mut self, f: &'ast TraitItemFn) {
        if !for_tests(&f.attrs) {
            visit::visit_trait_item_fn(self, f);
        }
    }

    fn visit_impl_item_const(&mut self, i: &'ast ImplItemConst) {
        if !for_tests(&i.attrs) {
            visit::visit_impl_item_const(self, i);
        }
    }

    fn visit_trait_item_const(&mut self, i: &'ast TraitItemConst) {
        if !for_tests(&i.attrs) {
            visit::visit_trait_item_const(self, i);
        }
    }

    fn visit_stmt(&mut self, stmt: &'ast Stmt) {
        if !for_tests(stmt_attrs(stmt)) {
            visit::visit_stmt(self, stmt);
        }
    }

    fn visit_arm(&mut self, arm: &'ast Arm) {
        if !for_tests(&arm.attrs) {
            visit::visit_arm(self, arm);
        }
    }

    fn visit_field_value(&mut self, field: &'ast FieldValue) {
        if !for_tests(&field.attrs) {
            visit::visit_field_value(self, field);
        }
    }

    fn visit_expr(&mut self, e: &'ast Expr) {
        if !for_tests(expr_attrs(e)) {
            visit::visit_expr(self, e);
        }
    }

    // A call names the constructor by a path, and so does code that passes it on as a value.
    fn visit_expr_path(&mut self, e: &'ast ExprPath) {
        let mut segments = e.path.segments.iter().rev().map(|segment| &segment.ident);
        if let (Some(name), Some(owner)) = (segments.next(), segments.next())
            && COPIES.iter().any(|copy| name == copy)
            && owner == "Image"
        {
            self.findings.push(finding(
                COPIED_SAMPLES,
                name.span(),
                format!(
                    "`Image::{name}` copies the samples, so the decoder holds the picture twice and `Limits::max_alloc` counts it once; \
                     reserve a `Vec<[u8; N]>` with an error path, fill it with `to_ne_bytes` and pass its `into_flattened()` to `Image::from_raw`"
                ),
            ));
        }
        visit::visit_expr_path(self, e);
    }

    fn visit_macro(&mut self, mac: &'ast Macro) {
        for arg in evaluated_macro_args(mac) {
            Copies::visit_expr(self, &arg);
        }
    }
}
