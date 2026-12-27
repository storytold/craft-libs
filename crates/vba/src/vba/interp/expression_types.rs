//! Declaration metadata is inspected without executing expressions or property getters.
use super::{Expr, Interp, ProcKind, Ty, UnOp, Value, VbaError, X, builtins, ty_of};
use crate::vba::ops_context::{Declared, result_type};
#[derive(Clone, Debug)]
pub(super) struct Shape {
    pub ty: Ty,
    pub array: bool,
    pub name: Option<String>,
    pub callable: bool,
}
impl Shape {
    fn declared(name: Option<&str>, array: bool) -> Self {
        Self { ty: ty_of(name), array, name: name.map(str::to_owned), callable: false }
    }
    pub(super) fn scalar(ty: Ty) -> Self {
        Self { ty, array: false, name: None, callable: false }
    }
    pub(super) fn context(&self) -> Declared {
        if self.array {
            return Declared::Other;
        }
        match self.ty {
            Ty::Variant => Declared::Variant,
            Ty::String => Declared::String,
            Ty::Boolean => Declared::Boolean,
            Ty::Object | Ty::Record => Declared::Other,
            _ => Declared::Numeric,
        }
    }
    fn result(context: Declared) -> Self {
        Self::scalar(match context {
            Declared::String => Ty::String,
            Declared::Boolean => Ty::Boolean,
            Declared::Numeric => Ty::Double,
            _ => Ty::Variant,
        })
    }
}
impl Interp<'_> {
    pub(super) fn expression_shape(&self, e: &Expr, depth: usize) -> X<Shape> {
        self.expression_shape_at(e, depth, self.frames.len().saturating_sub(1))
    }
    pub(super) fn expression_shape_at(&self, e: &Expr, depth: usize, frame: usize) -> X<Shape> {
        if depth > 64 {
            return Err(self.fail(VbaError::new(7)));
        }
        Ok(match e {
            Expr::Num(_, _) => Shape::scalar(Ty::Double),
            Expr::Single(_) => Shape::scalar(Ty::Single),
            Expr::Date(_) => Shape::scalar(Ty::Date),
            Expr::Wide(_) => Shape::scalar(Ty::LongLong),
            Expr::Currency(_) => Shape::scalar(Ty::Currency),
            Expr::Str(_) => Shape::scalar(Ty::String),
            Expr::Bool(_) | Expr::TypeOf(_, _) => Shape::scalar(Ty::Boolean),
            Expr::Empty | Expr::Null => Shape::scalar(Ty::Variant),
            Expr::Nothing | Expr::New(_) => Shape::declared(
                Some(match e {
                    Expr::New(n) => n,
                    _ => "Object",
                }),
                false,
            ),
            Expr::Name(n) => self.name_shape(n, depth + 1, frame)?,
            Expr::WithMember(n) => {
                let base = self.frames.get(frame).and_then(|f| f.with.last().map(|(_, shape)| shape.clone())).unwrap_or_else(|| Shape::scalar(Ty::Variant));
                self.member_shape(&base, n, depth + 1, frame)?
            }
            Expr::Member(obj, n) => {
                if let Expr::Name(module) = &**obj
                    && self.lookup_at(module, frame).is_none()
                    && let Some(mi) = self.module_index(module)
                {
                    self.module_shape(mi, n, depth + 1, frame)?
                } else {
                    self.member_shape(&self.expression_shape_at(obj, depth + 1, frame)?, n, depth + 1, frame)?
                }
            }
            Expr::Call(callee, _) => {
                let mut shape = self.expression_shape_at(callee, depth + 1, frame)?;
                if let Expr::Name(n) = &**callee
                    && let Some((mi, pi)) = self.find_proc_at(n, frame)
                    && let Some(p) = self.prog.modules.get(mi).and_then(|m| m.procs.get(pi))
                {
                    shape = self.shape_declared(mi, p.ret_ty.as_deref(), false)?;
                    shape.callable = true;
                }
                if shape.callable {
                    shape.callable = false;
                    shape
                } else if shape.array {
                    shape.array = false;
                    shape
                } else if shape.ty == Ty::Object {
                    if let Some(mi) = shape.name.as_deref().and_then(|n| self.module_index(n))
                        && let Some(n) = self.prog.modules.get(mi).and_then(|m| m.default_member.as_deref())
                    {
                        self.module_shape(mi, n, depth + 1, frame)?
                    } else {
                        Shape::scalar(Ty::Variant)
                    }
                } else {
                    shape
                }
            }
            Expr::Unary(op, a) => {
                let shape = self.expression_shape_at(a, depth + 1, frame)?;
                match (op, shape.context()) {
                    (_, Declared::Variant) => Shape::scalar(Ty::Variant),
                    (UnOp::Not, Declared::Boolean) => Shape::scalar(Ty::Boolean),
                    _ => Shape::scalar(Ty::Double),
                }
            }
            Expr::Binary(op, a, b) => {
                Shape::result(result_type(*op, self.expression_context(a, depth + 1, frame)?, self.expression_context(b, depth + 1, frame)?))
            }
        })
    }
    pub(super) fn expression_context(&self, e: &Expr, depth: usize, frame: usize) -> X<Declared> {
        let mut shape = self.expression_shape_at(e, depth + 1, frame)?;
        for _ in depth..64 {
            if shape.ty != Ty::Object || shape.array {
                return Ok(shape.context());
            }
            let Some(mi) = shape.name.as_deref().and_then(|n| self.module_index(n)) else {
                return Ok(Declared::Variant);
            };
            let Some(name) = self.prog.modules.get(mi).and_then(|m| m.default_member.as_deref()) else {
                return Ok(Declared::Other);
            };
            shape = self.module_shape(mi, name, depth + 1, frame)?;
        }
        Err(self.fail(VbaError::new(7)))
    }
    fn name_shape(&self, n: &str, depth: usize, frame: usize) -> X<Shape> {
        if let Some(f) = self.frames.get(frame)
            && let Some(param) =
                self.prog.modules.get(f.module).and_then(|m| m.procs.get(f.procedure)).and_then(|p| p.params.iter().find(|p| p.name.eq_ignore_ascii_case(n)))
        {
            return self.shape_declared(f.module, param.ty.as_deref(), param.array || param.param_array);
        }
        if let Some(s) = self.lookup_at(n, frame) {
            let v = s.borrow();
            return Ok(Shape { ty: v.ty, array: v.array, name: v.declared.clone(), callable: false });
        }
        if let Some((mi, pi)) = self.find_proc_at(n, frame)
            && let Some(p) = self.prog.modules.get(mi).and_then(|m| m.procs.get(pi))
        {
            let mut shape = self.shape_declared(mi, p.ret_ty.as_deref(), false)?;
            shape.callable = true;
            return Ok(shape);
        }
        if let Some(f) = self.frames.get(frame) {
            let m = &self.prog.modules.get(f.module).ok_or_else(|| self.fail(VbaError::new(5)))?;
            if let Some(v) = f.consts.get(&n.to_ascii_lowercase()) {
                let scope = m.procs.get(f.procedure).map(|p| p.name.to_ascii_lowercase()).unwrap_or_default();
                if let Some(t) = m.const_types.get(&format!("{scope}.{}", n.to_ascii_lowercase())) {
                    return Ok(Shape::declared(Some(t), false));
                }
                return Ok(value_shape(v));
            }
            if m.consts.iter().any(|(name, _, _)| name.eq_ignore_ascii_case(n)) {
                return self.module_shape(f.module, n, depth + 1, frame);
            }
        }
        if let Some(t) = builtin_type(n) {
            let mut shape = Shape::declared(Some(t), false);
            shape.callable = true;
            return Ok(shape);
        }
        if let Some(v) = builtins::constant(n) {
            return Ok(value_shape(&v));
        }
        for (mi, m) in self.prog.modules.iter().enumerate() {
            if m.consts.iter().any(|(name, _, public)| *public && name.eq_ignore_ascii_case(n)) {
                return self.module_shape(mi, n, depth + 1, frame);
            }
        }
        let default = self
            .frames
            .get(frame)
            .and_then(|f| self.prog.modules.get(f.module))
            .and_then(|m| n.chars().next().and_then(|c| m.default_types.get(&c.to_ascii_lowercase()).or_else(|| m.default_types.get(&'*'))));
        Ok(Shape::declared(default.map(String::as_str), false))
    }
    fn module_shape(&self, mi: usize, n: &str, depth: usize, frame: usize) -> X<Shape> {
        if depth > 64 {
            return Err(self.fail(VbaError::new(7)));
        }
        let m = self.prog.modules.get(mi).ok_or_else(|| self.fail(VbaError::new(5)))?;
        if let Some((v, _)) = m.vars.iter().find(|(v, _)| v.name.eq_ignore_ascii_case(n)) {
            return self.shape_declared(mi, v.ty.as_deref(), v.dims.is_some());
        }
        if let Some(p) = m.procs.iter().find(|p| p.name.eq_ignore_ascii_case(n) && matches!(p.kind, ProcKind::Function | ProcKind::PropertyGet)) {
            let mut shape = self.shape_declared(mi, p.ret_ty.as_deref(), false)?;
            shape.callable = true;
            return Ok(shape);
        }
        if let Some((name, e, _)) = m.consts.iter().find(|(name, _, _)| name.eq_ignore_ascii_case(n)) {
            if let Some(t) = m.const_types.get(&format!(".{}", name.to_ascii_lowercase())) {
                return Ok(Shape::declared(Some(t), false));
            }
            // Constant expressions cannot invoke getters. Resolve aliases in their own module.
            if let Expr::Name(alias) = e {
                return self.module_shape(mi, alias, depth + 1, frame);
            }
            return self.constant_shape(mi, e, depth + 1, frame);
        }
        if let Some(d) = m.declares.iter().find(|d| d.name.eq_ignore_ascii_case(n)) {
            return Ok(Shape::declared(d.ret_ty.as_deref(), false));
        }
        Ok(Shape::scalar(Ty::Variant))
    }
    pub(super) fn constant_shape(&self, module: usize, e: &Expr, depth: usize, frame: usize) -> X<Shape> {
        if depth > 64 {
            return Err(self.fail(VbaError::new(7)));
        }
        Ok(match e {
            Expr::Name(n) if self.prog.modules.get(module).is_some_and(|m| m.consts.iter().any(|(name, _, _)| name.eq_ignore_ascii_case(n))) => {
                self.module_shape(module, n, depth + 1, frame)?
            }
            Expr::Unary(op, a) => {
                let context = self.constant_shape(module, a, depth + 1, frame)?.context();
                Shape::result(if context == Declared::Variant {
                    context
                } else if *op == UnOp::Not && context == Declared::Boolean {
                    Declared::Boolean
                } else {
                    Declared::Numeric
                })
            }
            Expr::Binary(op, a, b) => Shape::result(result_type(
                *op,
                self.constant_shape(module, a, depth + 1, frame)?.context(),
                self.constant_shape(module, b, depth + 1, frame)?.context(),
            )),
            _ => self.expression_shape_at(e, depth + 1, frame)?,
        })
    }
    fn shape_declared(&self, mi: usize, name: Option<&str>, array: bool) -> X<Shape> {
        Ok(Shape { ty: self.declared_ty(mi, name)?, array, name: self.canonical_type(mi, name)?, callable: false })
    }
    fn member_shape(&self, base: &Shape, n: &str, depth: usize, frame: usize) -> X<Shape> {
        if base.ty == Ty::Variant {
            return Ok(Shape::scalar(Ty::Variant));
        }
        if let Some(name) = &base.name {
            if base.ty == Ty::Record {
                let mi = self.frames.get(frame).map(|f| f.module).unwrap_or(0);
                if let Some((owner, r)) = self.record_def(mi, name)?
                    && let Some(f) = r.fields.iter().find(|f| f.name.eq_ignore_ascii_case(n))
                {
                    return self.shape_declared(owner, f.ty.as_deref(), f.dims.is_some());
                }
            }
            if base.ty == Ty::Object
                && let Some(mi) = self.module_index(name)
            {
                return self.module_shape(mi, n, depth + 1, frame);
            }
            if base.ty == Ty::Object {
                return Ok(host_shape(name, n));
            }
        }
        Ok(Shape::scalar(Ty::Variant))
    }
}
fn value_shape(v: &Value) -> Shape {
    Shape::scalar(match v {
        Value::Empty | Value::Null | Value::Missing | Value::Error(_) => Ty::Variant,
        Value::Str(_) => Ty::String,
        Value::Bool(_) => Ty::Boolean,
        Value::Object(_) | Value::Nothing => Ty::Object,
        _ => Ty::Double,
    })
}
fn builtin_type(n: &str) -> Option<&'static str> {
    Some(match n.to_ascii_lowercase().as_str() {
        "cbyte" => "Byte",
        "cint" => "Integer",
        "clng" => "Long",
        "clngptr" | "clnglng" => "LongLong",
        "csng" | "rnd" => "Single",
        "cdbl" => "Double",
        "ccur" => "Currency",
        "cstr" | "typename" | "left" | "left$" | "right" | "right$" | "mid" | "mid$" | "trim" | "trim$" | "ltrim" | "rtrim" | "ucase" | "lcase" | "chr"
        | "chrw" | "space" | "string" | "hex" | "oct" | "str" | "format" | "format$" | "monthname" | "weekdayname" | "error" | "error$" => "String",
        "cbool" | "isnumeric" | "isempty" | "isnull" | "isarray" | "isobject" | "iserror" | "ismissing" | "isdate" => "Boolean",
        "len" | "lenb" | "instr" | "instrrev" | "lbound" | "ubound" | "rgb" | "freefile" | "lof" | "seek" => "Long",
        "vartype" | "strcomp" | "ascw" | "ascb" => "Integer",
        "instrb" | "qbcolor" => "Long",
        "leftb" | "leftb$" | "rightb" | "rightb$" | "midb" | "midb$" | "chrb" | "chrb$" | "chrw$" => "String",
        "weekday" | "filter" | "partition" => "Variant",
        "sln" | "syd" => "Double",
        "cdate" | "cvdate" | "date" | "now" | "time" | "dateserial" | "timeserial" => "Date",
        "range" | "cells" | "rows" | "columns" | "activecell" | "selection" => "Range",
        "application" => "Application",
        "thisworkbook" | "activeworkbook" => "Workbook",
        "activesheet" => "Worksheet",
        "worksheetfunction" => "WorksheetFunction",
        "chartobjects" => "ChartObjects",
        "strconv" | "dateadd" | "datediff" | "datepart" | "cdec" | "cverr" | "array" | "split" | "iif" | "choose" | "switch" | "abs" | "int" | "fix"
        | "round" => "Variant",
        _ => return None,
    })
}
fn host_shape(receiver: &str, n: &str) -> Shape {
    let receiver = receiver.to_ascii_lowercase();
    let n = n.to_ascii_lowercase();
    let ty = match (receiver.as_str(), n.as_str()) {
        ("range", "value" | "value2" | "formula" | "numberformat" | "text") => "Variant",
        ("range", "address" | "addresslocal") => "String",
        ("range", "row" | "column" | "count" | "countlarge") => "Long",
        ("range", "font") => "Font",
        ("range", "interior") => "Interior",
        ("range", "offset" | "resize" | "cells" | "item" | "rows" | "columns" | "usedrange" | "currentregion" | "mergearea" | "entirerow" | "entirecolumn") => {
            "Range"
        }
        ("range", "parent" | "worksheet") => "Worksheet",
        ("workbook" | "worksheet" | "application" | "font", "name") => "String",
        ("workbook", "fullname" | "path") => "String",
        ("application", "range" | "cells" | "activecell" | "selection") | ("worksheet", "range" | "cells" | "usedrange") => "Range",
        ("application", "thisworkbook" | "activeworkbook") | ("worksheet", "parent") => "Workbook",
        ("application" | "workbook", "activesheet") | ("worksheets", "item") => "Worksheet",
        ("workbook" | "application", "worksheets" | "sheets") => "Worksheets",
        ("worksheet", "shapes") => "Shapes",
        ("shapes", "item" | "addshape" | "addtextbox") => "Shape",
        ("shape", "fill") => "FillFormat",
        ("shape", "line") => "LineFormat",
        ("shape", "textframe") => "TextFrame",
        ("fillformat" | "lineformat", "forecolor") => "ColorFormat",
        ("textframe", "characters") => "Characters",
        ("worksheet" | "application", "chartobjects") => "ChartObjects",
        ("chartobjects", "item" | "add") => "ChartObject",
        ("chartobject", "chart") => "Chart",
        ("chart", "seriescollection") => "SeriesCollection",
        ("seriescollection", "item" | "newseries") => "Series",
        ("chart", "charttitle") => "ChartTitle",
        ("chart", "legend") => "Legend",
        ("range", "comment" | "addcomment") | ("comments", "item") => "Comment",
        ("range", "validation") => "Validation",
        ("range", "formatconditions") => "FormatConditions",
        ("formatconditions", "addtop10") => "Top10",
        ("formatconditions", "addaboveaverage") => "AboveAverage",
        ("formatconditions", "adduniquevalues") => "UniqueValues",
        ("formatconditions", "addcolorscale") => "ColorScale",
        ("formatconditions", "adddatabar") => "Databar",
        ("formatconditions", "addiconsetcondition") => "IconSetCondition",
        ("colorscale", "colorscalecriteria") => "ColorScaleCriteria",
        ("colorscalecriteria", "item") => "ColorScaleCriterion",
        ("colorscalecriterion", "formatcolor") | ("databar", "barcolor") => "FormatColor",
        ("databar", "minpoint" | "maxpoint") => "ConditionValue",
        ("iconsetcondition", "iconcriteria") => "IconCriteria",
        ("iconcriteria", "item") => "IconCriterion",
        ("formatcondition" | "top10" | "aboveaverage" | "uniquevalues", "borders") => "Borders",
        ("top10" | "aboveaverage" | "uniquevalues", "font") => "Font",
        ("top10" | "aboveaverage" | "uniquevalues", "interior") => "Interior",
        ("formatconditions", "item" | "add") => "FormatCondition",
        ("formatconditions", "count") | ("formatcondition", "type" | "operator" | "priority") => "Long",
        ("formatcondition", "stopiftrue") => "Boolean",
        ("formatcondition", "formula1" | "formula2" | "numberformat") => "String",
        ("formatcondition", "appliesto") | ("formatconditions", "parent") => "Range",
        ("formatcondition", "font") => "Font",
        ("formatcondition", "interior") => "Interior",
        ("worksheet", "comments") => "Comments",
        ("range" | "worksheet", "hyperlinks") => "Hyperlinks",
        ("hyperlinks", "item" | "add") => "Hyperlink",
        ("comment", "parent") | ("hyperlink", "range") => "Range",
        ("comments" | "hyperlinks", "count") | ("validation", "operator" | "type" | "alertstyle") => "Long",
        ("comment", "visible") | ("validation", "showinput" | "showerror" | "incelldropdown" | "ignoreblank") => "Boolean",
        ("comment", "text" | "author")
        | ("hyperlink", "address" | "subaddress" | "texttodisplay" | "screentip")
        | ("validation", "inputtitle" | "inputmessage" | "errortitle" | "errormessage" | "formula1" | "formula2") => "String",
        ("workbook", "pivotcaches") => "PivotCaches",
        ("pivotcaches", "item" | "create" | "add") | ("pivottable", "pivotcache") => "PivotCache",
        ("worksheet" | "application", "pivottables") => "PivotTables",
        ("pivottables", "item") | ("pivotcache", "createpivottable") | ("range", "pivottable") => "PivotTable",
        ("pivottable", "pivotfields" | "rowfields" | "columnfields" | "pagefields" | "datafields" | "hiddenfields" | "visiblefields") => "PivotFields",
        ("pivottable", "adddatafield") | ("pivotfields", "item") => "PivotField",
        ("pivotfield", "pivotitems") => "PivotItems",
        ("pivotitems", "item") => "PivotItem",
        ("pivottable", "tablerange1" | "tablerange2" | "getpivotdata") => "Range",
        ("application", "worksheetfunction") => "WorksheetFunction",
        (
            "worksheets" | "areas" | "listobjects" | "listrows" | "listcolumns" | "names" | "borders" | "pivotcaches" | "pivottables" | "pivotfields"
            | "pivotitems",
            "count",
        ) => "Long",
        _ => "Variant",
    };
    let mut shape = Shape::declared(Some(ty), false);
    shape.callable = true;
    shape
}
