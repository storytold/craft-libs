//! Checked named arguments and Excel operations over the command host.
use super::{Args, Excel, Host, Json, R, Value, VbaError, XlObj, XlRange, json, parse_address, to_json};

pub(super) fn bind(args: Args, named: &[(String, Value)], names: &[&str], required: usize) -> R<Vec<Value>> {
    if args.len() > names.len() {
        return Err(VbaError::new(450));
    }
    let mut out = vec![Value::Missing; names.len()];
    let mut seen = vec![false; names.len()];
    for (i, v) in args.iter().enumerate() {
        if let (Some(slot), Some(mark)) = (out.get_mut(i), seen.get_mut(i)) {
            *slot = v.clone();
            *mark = true;
        }
    }
    for (name, v) in named {
        let i = names.iter().position(|n| n.eq_ignore_ascii_case(name)).ok_or(VbaError::new(448))?;
        if seen.get(i) == Some(&true) {
            return Err(VbaError::new(450));
        }
        if let (Some(slot), Some(mark)) = (out.get_mut(i), seen.get_mut(i)) {
            *slot = v.clone();
            *mark = true;
        }
    }
    if out.iter().take(required).any(|v| matches!(v, Value::Missing)) {
        return Err(VbaError::new(449));
    }
    Ok(out)
}
pub(super) fn put(target: &mut Json, key: &str, value: Json) -> R<()> {
    let map = target.as_object_mut().ok_or(VbaError::new(13))?;
    map.insert(key.to_owned(), value);
    Ok(())
}
fn supplied(v: &Value) -> bool {
    !matches!(v, Value::Missing)
}
fn number(v: &Value, default: i32) -> R<i32> {
    if supplied(v) { v.to_i32() } else { Ok(default) }
}
fn boolean(v: &Value, default: bool) -> R<bool> {
    if supplied(v) { v.to_bool() } else { Ok(default) }
}

fn formula_token(value: &Value) -> R<String> {
    Ok(match value {
        Value::Str(s) => {
            if s.len() > 65_536 {
                return Err(VbaError::new(7));
            }
            format!("\"{}\"", s.replace('"', "\"\""))
        }
        Value::Bool(true) => "TRUE".into(),
        Value::Bool(false) => "FALSE".into(),
        Value::Empty => "0".into(),
        Value::Missing => String::new(),
        Value::Error(code) => super::CELL_ERRORS.iter().find(|(n, _)| n == code).map(|(_, text)| text.to_string()).ok_or(VbaError::new(1004))?,
        Value::Null => return Err(VbaError::new(94)),
        Value::Array(_) | Value::Object(_) | Value::Record(_) => return Err(VbaError::new(13)),
        v => {
            let n = v.to_f64()?;
            if !n.is_finite() {
                return Err(VbaError::new(1004));
            }
            n.to_string()
        }
    })
}

fn formula_array(array: &crate::vba::value::Array) -> R<String> {
    if array.data.len() > 10_000 {
        return Err(VbaError::new(7));
    }
    // VBA array storage is row-major. Worksheet indices start at one,
    // independently of the SAFEARRAY's lower bounds.
    let extent = |bounds: &(i64, i64)| -> R<usize> {
        bounds.1.checked_sub(bounds.0).and_then(|n| n.checked_add(1)).and_then(|n| usize::try_from(n).ok()).filter(|n| *n > 0).ok_or(VbaError::new(1004))
    };
    let (height, width) = match array.bounds.as_slice() {
        [columns] => (1, extent(columns)?),
        [rows, columns] => (extent(rows)?, extent(columns)?),
        _ => return Err(VbaError::with(1004, "WorksheetFunction supports one- or two-dimensional arrays")),
    };
    if height.checked_mul(width) != Some(array.data.len()) {
        return Err(VbaError::new(1004));
    }
    let mut out = String::from("{");
    for (i, value) in array.data.iter().enumerate() {
        if i > 0 {
            out.push(if i % width == 0 { ';' } else { ',' });
        }
        // Empty entries become numeric zero, matching an uninitialized Variant element.
        let token = if matches!(value, Value::Missing) { "0".into() } else { formula_token(value)? };
        if out.len().saturating_add(token.len()) > 65_535 {
            return Err(VbaError::new(7));
        }
        out.push_str(&token);
    }
    out.push('}');
    Ok(out)
}

impl Excel {
    pub(super) fn aggregate(&mut self, host: &mut dyn Host, name: &str, args: Args, named: &[(String, Value)]) -> R<Value> {
        if !named.is_empty() {
            return Err(VbaError::new(448));
        }
        if args.is_empty() || args.len() > 30 {
            return Err(VbaError::new(if args.is_empty() { 449 } else { 450 }));
        }
        let count_only = name == "count";
        let (mut count, mut sum, mut min, mut max) = (0usize, 0.0_f64, None::<f64>, None::<f64>);
        let mut add = |value: &Value, collection: bool| -> R<()> {
            let n = match value {
                Value::Empty | Value::Missing => return Ok(()),
                Value::Null => return Err(VbaError::new(94)),
                Value::Error(_) if count_only => return Ok(()),
                Value::Error(_) => return Err(VbaError::new(1004)),
                Value::Bool(_) | Value::Str(_) if collection => return Ok(()),
                Value::Bool(b) => {
                    if *b {
                        1.0
                    } else {
                        0.0
                    }
                }
                Value::Str(_) => match value.to_f64() {
                    Ok(n) => n,
                    Err(_) if count_only => return Ok(()),
                    Err(_) => return Err(VbaError::new(1004)),
                },
                v if v.is_numeric() => v.to_f64()?,
                _ => return Err(VbaError::new(13)),
            };
            if !n.is_finite() {
                return Err(VbaError::new(1004));
            }
            count += 1;
            if matches!(name, "sum" | "average") {
                sum += n;
                if !sum.is_finite() {
                    return Err(VbaError::new(1004));
                }
            }
            min = Some(min.map_or(n, |m| m.min(n)));
            max = Some(max.map_or(n, |m| m.max(n)));
            Ok(())
        };
        let mut remaining = super::MAX_CELLS;
        for value in args {
            match value {
                Value::Object(crate::vba::value::Obj::Xl(object)) => {
                    for range in self.object_ranges(object)? {
                        remaining = remaining.checked_sub(range.count()).ok_or_else(|| VbaError::new(7))?;
                        for v in self.values(host, &range)?.iter().flatten() {
                            // Preserve errors even when the host knows a newer error
                            // token that has no legacy CVErr mapping in this runtime.
                            if v.get("error").is_some() {
                                if count_only {
                                    continue;
                                }
                                return Err(VbaError::new(1004));
                            }
                            add(&super::to_value(v), true)?;
                        }
                    }
                }
                Value::Array(array) => {
                    let array = array.try_borrow().map_err(|_| VbaError::new(7))?;
                    remaining = remaining.checked_sub(array.data.len() as u64).ok_or_else(|| VbaError::new(7))?;
                    for v in &array.data {
                        add(v, true)?;
                    }
                }
                v => add(v, false)?,
            }
        }
        Ok(Value::Double(match name {
            "count" => count as f64,
            "min" => min.unwrap_or(0.0),
            "max" => max.unwrap_or(0.0),
            "average" if count == 0 => return Err(VbaError::new(1004)),
            "average" => sum / count as f64,
            _ => sum,
        }))
    }

    pub(super) fn counta(&mut self, host: &mut dyn Host, args: Args, named: &[(String, Value)]) -> R<Value> {
        if !named.is_empty() {
            return Err(VbaError::new(448));
        }
        if args.is_empty() || args.len() > 30 {
            return Err(VbaError::new(if args.is_empty() { 449 } else { 450 }));
        }
        fn occupied(value: &Value) -> R<usize> {
            match value {
                Value::Empty | Value::Missing => Ok(0),
                Value::Null => Err(VbaError::new(94)),
                Value::Object(_) | Value::Array(_) | Value::Record(_) => Err(VbaError::new(13)),
                _ => Ok(1),
            }
        }
        let mut count = 0usize;
        let mut remaining = super::MAX_CELLS;
        for value in args {
            match value {
                Value::Object(crate::vba::value::Obj::Xl(object)) => {
                    for range in self.object_ranges(object)? {
                        remaining = remaining.checked_sub(range.count()).ok_or_else(|| VbaError::new(7))?;
                        count += self.values(host, &range)?.iter().flatten().filter(|v| !v.is_null()).count();
                    }
                }
                Value::Array(array) => {
                    let array = array.try_borrow().map_err(|_| VbaError::new(7))?;
                    remaining = remaining.checked_sub(array.data.len() as u64).ok_or_else(|| VbaError::new(7))?;
                    for item in &array.data {
                        count += occupied(item)?;
                    }
                }
                other => count += occupied(other)?,
            }
        }
        Ok(Value::Double(count as f64))
    }
    fn ref_path(&self, v: &Value) -> R<Json> {
        match v {
            Value::Object(crate::vba::value::Obj::Xl(XlObj::Range(r))) => Ok(self.range_path(r)),
            _ => Err(VbaError::new(13)),
        }
    }
    pub(super) fn operation(&mut self, host: &mut dyn Host, r: XlRange, p: &str, params: Json, mutates: bool) -> R<Json> {
        if mutates {
            self.cache.clear();
            self.used.clear();
            self.wrote = true;
        }
        self.call_host(host, self.range_path(&r), p, vec![params])
    }
    pub(super) fn range_result(&mut self, v: &Json) -> R<Value> {
        if v.is_null() {
            return Ok(Value::Nothing);
        }
        let parse = |me: &mut Self, v: &Json| -> R<XlRange> {
            let (sheet, (r1, c1, r2, c2)) = v.as_str().and_then(parse_address).ok_or(VbaError::new(1004))?;
            Ok(XlRange { sheet: me.sheet_id(&sheet), r1, c1, r2, c2 })
        };
        let o = if let Some(a) = v.as_array() {
            if a.is_empty() || a.len() > 65_536 {
                return Err(VbaError::new(1004));
            }
            let mut ranges = Vec::new();
            for v in a {
                ranges.push(parse(self, v)?);
            }
            if ranges.len() == 1 { XlObj::Range(*ranges.first().ok_or(VbaError::new(1004))?) } else { XlObj::MultiRange(ranges.into()) }
        } else {
            XlObj::Range(parse(self, v)?)
        };
        Ok(Value::Object(crate::vba::value::Obj::Xl(o)))
    }
    pub(super) fn range_operation(&mut self, host: &mut dyn Host, r: XlRange, p: &str, args: Args, named: &[(String, Value)]) -> R<Value> {
        match p {
            "find" | "findnext" | "findprevious" => self.find_range(host, r, p, args, named),
            "currentregion" => {
                bind(args, named, &[], 0)?;
                let out = self.operation(host, r, p, json!({}), false)?;
                self.range_result(&out)
            }
            "specialcells" => {
                let a = bind(args, named, &["Type", "Value"], 1)?;
                let out = self.operation(
                    host,
                    r,
                    p,
                    json!({"type":a.first().ok_or(VbaError::new(449))?.to_i32()?,"value":number(a.get(1).ok_or(VbaError::new(449))?,23)?}),
                    false,
                )?;
                self.range_result(&out)
            }
            "sort" => self.sort_range(host, r, args, named),
            "autofilter" => self.filter_range(host, r, args, named),
            "copy" | "cut" => {
                let a = bind(args, named, &["Destination"], 0)?;
                let dest = a.first().filter(|v| supplied(v)).map(|v| self.ref_path(v)).transpose()?;
                self.operation(host, r, p, json!({"destination":dest}), true)?;
                Ok(Value::Empty)
            }
            "pastespecial" => {
                let a = bind(args, named, &["Paste", "Operation", "SkipBlanks", "Transpose"], 0)?;
                self.operation(host,r,p,json!({"paste":number(a.first().ok_or(VbaError::new(449))?,-4104)?,"operation":number(a.get(1).ok_or(VbaError::new(449))?,-4142)?,"skipBlanks":boolean(a.get(2).ok_or(VbaError::new(449))?,false)?,"transpose":boolean(a.get(3).ok_or(VbaError::new(449))?,false)?}),true)?;
                Ok(Value::Empty)
            }
            "insert" | "delete" => {
                let a = bind(args, named, if p == "insert" { &["Shift", "CopyOrigin"] } else { &["Shift"] }, 0)?;
                let default = if r.c1 == 0 && r.c2 == super::MAX_COLS - 1 {
                    0
                } else if r.r1 == 0 && r.r2 == super::MAX_ROWS - 1 {
                    1
                } else if p == "insert" {
                    -4121
                } else {
                    -4162
                };
                let shift = number(a.first().ok_or(VbaError::new(449))?, default)?;
                if a.get(1).is_some_and(supplied) && number(a.get(1).ok_or(VbaError::new(449))?, 0)? != 0 {
                    return Err(VbaError::with(1004, "CopyOrigin is supported only for xlFormatFromLeftOrAbove"));
                }
                self.operation(host, r, p, json!({"shift":shift}), true)?;
                Ok(Value::Empty)
            }
            "autofit" => {
                bind(args, named, &[], 0)?;
                let rows = r.c1 == 0 && r.c2 == super::MAX_COLS - 1;
                let cols = r.r1 == 0 && r.r2 == super::MAX_ROWS - 1;
                if !rows && !cols {
                    return Err(VbaError::new(1004));
                }
                self.operation(host, r, p, json!({"rows":rows}), true)?;
                Ok(Value::Empty)
            }
            "rowheight" | "columnwidth" | "height" | "width" => {
                bind(args, named, &[], 0)?;
                let out = self.load(host, self.range_path(&r), &[p])?;
                Ok(match out.get(p) {
                    Some(Json::Null) => Value::Null,
                    Some(v) => super::to_value(v),
                    None => return Err(VbaError::new(1004)),
                })
            }
            "areas" => {
                bind(args, named, &[], 0)?;
                Ok(Value::Object(crate::vba::value::Obj::Xl(XlObj::Areas(vec![r].into()))))
            }
            _ => Err(VbaError::new(438)),
        }
    }
    fn find_range(&mut self, host: &mut dyn Host, r: XlRange, p: &str, args: Args, named: &[(String, Value)]) -> R<Value> {
        let mut opts = if self.find_state.is_object() {
            self.find_state.clone()
        } else {
            json!({"lookIn":-4123,"lookAt":2,"searchOrder":1,"searchDirection":1,"matchCase":false})
        };
        if p == "find" {
            let a = bind(args, named, &["What", "After", "LookIn", "LookAt", "SearchOrder", "SearchDirection", "MatchCase", "MatchByte", "SearchFormat"], 1)?;
            let what = a.first().ok_or(VbaError::new(449))?.to_str()?;
            if what.len() > 65_536 {
                return Err(VbaError::new(7));
            }
            put(&mut opts, "what", json!(what))?;
            put(
                &mut opts,
                "after",
                match a.get(1).filter(|v| supplied(v)) {
                    Some(v) => self.ref_path(v)?,
                    None => Json::Null,
                },
            )?;
            for (i, key) in [(2, "lookIn"), (3, "lookAt"), (4, "searchOrder")] {
                if let Some(v) = a.get(i).filter(|v| supplied(v)) {
                    put(&mut opts, key, json!(v.to_i32()?))?;
                }
            }
            put(&mut opts, "searchDirection", json!(number(a.get(5).ok_or(VbaError::new(449))?, 1)?))?;
            put(&mut opts, "matchCase", json!(boolean(a.get(6).ok_or(VbaError::new(449))?, false)?))?;
            for i in [7, 8] {
                if boolean(a.get(i).ok_or(VbaError::new(449))?, false)? {
                    return Err(VbaError::with(1004, "MatchByte and SearchFormat require unsupported Excel metadata"));
                }
            }
        } else {
            let a = bind(args, named, &["After"], 0)?;
            if opts.get("what").is_none() {
                return Ok(Value::Nothing);
            }
            put(&mut opts, "searchDirection", json!(if p == "findprevious" { 2 } else { 1 }))?;
            if let Some(v) = a.first().filter(|v| supplied(v)) {
                put(&mut opts, "after", self.ref_path(v)?)?;
            }
        }
        let out = self.operation(host, r, "find", opts.clone(), false)?;
        if let Value::Object(crate::vba::value::Obj::Xl(XlObj::Range(found))) = self.range_result(&out)? {
            put(&mut opts, "after", self.range_path(&found))?;
        }
        self.find_state = opts;
        self.range_result(&out)
    }
    fn sort_range(&mut self, host: &mut dyn Host, r: XlRange, args: Args, named: &[(String, Value)]) -> R<Value> {
        let names = [
            "Key1",
            "Order1",
            "Key2",
            "Type",
            "Order2",
            "Key3",
            "Order3",
            "Header",
            "OrderCustom",
            "MatchCase",
            "Orientation",
            "SortMethod",
            "DataOption1",
            "DataOption2",
            "DataOption3",
        ];
        let a = bind(args, named, &names, 0)?;
        let mut keys = Vec::new();
        for (ki, oi) in [(0, 1), (2, 4), (5, 6)] {
            if let Some(v) = a.get(ki).filter(|v| supplied(v)) {
                let key = match v {
                    Value::Str(s) => json!({"address":s.as_ref()}),
                    _ => json!({"path":self.ref_path(v)?}),
                };
                keys.push(json!({"key":key,"order":number(a.get(oi).ok_or(VbaError::new(449))?,1)?}));
            }
        }
        if keys.is_empty() {
            keys.push(json!({"key":{"address":r.cell(r.r1,r.c1).a1()},"order":number(a.get(1).ok_or(VbaError::new(449))?,1)?}));
        }
        for (i, default) in [(3, 1), (8, 1), (11, 1), (12, 0), (13, 0), (14, 0)] {
            if number(a.get(i).ok_or(VbaError::new(449))?, default)? != default {
                return Err(VbaError::with(1004, "This sort option is not supported"));
            }
        }
        self.operation(host,r,"sort",json!({"keys":keys,"header":number(a.get(7).ok_or(VbaError::new(449))?,2)?,"matchCase":boolean(a.get(9).ok_or(VbaError::new(449))?,false)?,"orientation":number(a.get(10).ok_or(VbaError::new(449))?,2)?}),true)?;
        Ok(Value::Empty)
    }
    fn filter_range(&mut self, host: &mut dyn Host, r: XlRange, args: Args, named: &[(String, Value)]) -> R<Value> {
        let a = bind(args, named, &["Field", "Criteria1", "Operator", "Criteria2", "SubField", "VisibleDropDown"], 0)?;
        if a.get(4).is_some_and(supplied) {
            return Err(VbaError::with(1004, "Rich-data SubField filters are not supported"));
        }
        if !boolean(a.get(5).ok_or(VbaError::new(449))?, true)? {
            return Err(VbaError::with(1004, "Per-field drop-down visibility is not supported"));
        }
        let criterion = |v: &Value| -> R<Json> {
            if matches!(v, Value::Missing) {
                return Ok(Json::Null);
            }
            if let Value::Array(a) = v {
                let a = a.try_borrow().map_err(|_| VbaError::new(7))?;
                if a.data.len() > 10_000 {
                    return Err(VbaError::new(7));
                }
                return a.data.iter().map(to_json).collect::<R<Vec<_>>>().map(Json::Array);
            }
            to_json(v)
        };
        let field = number(a.first().ok_or(VbaError::new(449))?, 0)?;
        if field == 0 && a.iter().any(supplied) {
            return Err(VbaError::with(1004, "Field must be one or greater when filter arguments are supplied"));
        }
        self.operation(host,r,"autofilter",json!({"field":field,"criteria1":criterion(a.get(1).ok_or(VbaError::new(449))?)?,"criteria2":criterion(a.get(3).ok_or(VbaError::new(449))?)?,"operator":number(a.get(2).ok_or(VbaError::new(449))?,0)?}),true)?;
        Ok(Value::Empty)
    }
    pub(super) fn assign_size(&mut self, host: &mut dyn Host, r: XlRange, p: &str, args: Args, value: &Value) -> R<()> {
        if !args.is_empty() {
            return Err(VbaError::new(450));
        }
        self.operation(host, r, "size", json!({"property":p,"value":value.to_f64()?}), true)?;
        Ok(())
    }
    pub(super) fn worksheet_function(&mut self, host: &mut dyn Host, name: &str, args: Args, named: &[(String, Value)]) -> R<Value> {
        if !named.is_empty() {
            return Err(VbaError::new(448));
        }
        if args.len() > 30 {
            return Err(VbaError::new(450));
        }
        let allowed = [
            "sum",
            "max",
            "min",
            "average",
            "count",
            "counta",
            "vlookup",
            "hlookup",
            "match",
            "index",
            "countif",
            "sumif",
            "iferror",
            "if",
            "round",
            "roundup",
            "rounddown",
            "sumifs",
            "countifs",
            "sumproduct",
            "text",
        ];
        if !allowed.contains(&name) {
            return Err(VbaError::new(438));
        }
        let required = match name {
            "sumifs" => 3,
            "countifs" | "text" => 2,
            "sumproduct" => 1,
            _ => 0,
        };
        if args.len() < required || args.iter().take(required).any(|v| matches!(v, Value::Missing)) {
            return Err(VbaError::new(449));
        }
        if name == "text" && args.len() > 2 {
            return Err(VbaError::new(450));
        }
        if (name == "sumifs" && args.len().is_multiple_of(2)) || (name == "countifs" && !args.len().is_multiple_of(2)) {
            return Err(VbaError::new(1004));
        }
        if matches!(name, "sumifs" | "countifs") {
            for (i, arg) in args.iter().enumerate() {
                let range = if name == "sumifs" { i == 0 || i % 2 == 1 } else { i % 2 == 0 };
                if range && !matches!(arg, Value::Object(crate::vba::value::Obj::Xl(XlObj::Range(_)))) {
                    return Err(VbaError::with(1004, "Criteria ranges must be worksheet ranges"));
                }
            }
        }
        let mut tokens = Vec::new();
        for v in args {
            let t = match v {
                Value::Object(crate::vba::value::Obj::Xl(XlObj::Range(r))) => {
                    let name = self.sheets.get(r.sheet).ok_or(VbaError::new(9))?;
                    format!("'{}'!{}", name.replace('\'', "''"), r.a1())
                }
                Value::Array(a) => {
                    let a = a.try_borrow().map_err(|_| VbaError::new(7))?;
                    formula_array(&a)?
                }
                v => formula_token(v)?,
            };
            if tokens.iter().map(String::len).sum::<usize>().saturating_add(t.len()) > 65_536 {
                return Err(VbaError::new(7));
            }
            tokens.push(t);
        }
        let formula = format!("={}({})", name.to_ascii_uppercase(), tokens.join(","));
        if formula.len() > 65_536 {
            return Err(VbaError::new(7));
        }
        let out = self.call_host(host, json!([{"p":"workbook"}]), "evaluate", vec![json!(formula)])?;
        if out.get("error").is_some() {
            return Err(VbaError::with(1004, out.to_string()));
        }
        Ok(super::to_value(&out))
    }
}
