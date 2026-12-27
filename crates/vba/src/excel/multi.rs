//! Bounded range algebra; never expands a rectangle into individual cells.
use super::operations::bind;
use super::{Args, Excel, Host, Json, MAX_COLS, MAX_ROWS, R, Value, VbaError, XlObj, XlRange, col_name, json, parse_a1, parse_address};
use std::rc::Rc;
const MAX_AREAS: usize = 4096;
const MAX_WORK: usize = 1_000_000;
fn object(o: XlObj) -> Value {
    Value::Object(crate::vba::value::Obj::Xl(o))
}
fn intersection(a: XlRange, b: XlRange) -> Option<XlRange> {
    let r = XlRange { sheet: a.sheet, r1: a.r1.max(b.r1), c1: a.c1.max(b.c1), r2: a.r2.min(b.r2), c2: a.c2.min(b.c2) };
    (a.sheet == b.sheet && r.r1 <= r.r2 && r.c1 <= r.c2).then_some(r)
}
fn charge(work: &mut usize) -> R<()> {
    *work = work.checked_sub(1).ok_or_else(|| VbaError::with(1004, "Range algebra is too complex"))?;
    Ok(())
}
/// Remove overlap, then join matching row/column spans. Memory depends on area count, not size.
fn normalize(input: Vec<XlRange>, work: &mut usize) -> R<Vec<XlRange>> {
    let mut out: Vec<XlRange> = Vec::new();
    for r in input {
        let mut pieces = vec![r];
        for old in &out {
            let mut next = Vec::new();
            for p in pieces {
                charge(work)?;
                if let Some(i) = intersection(p, *old) {
                    if p.r1 < i.r1 {
                        next.push(XlRange { r2: i.r1 - 1, ..p });
                    }
                    if p.r2 > i.r2 {
                        next.push(XlRange { r1: i.r2 + 1, ..p });
                    }
                    if p.c1 < i.c1 {
                        next.push(XlRange { r1: i.r1, r2: i.r2, c2: i.c1 - 1, ..p });
                    }
                    if p.c2 > i.c2 {
                        next.push(XlRange { r1: i.r1, r2: i.r2, c1: i.c2 + 1, ..p });
                    }
                } else {
                    next.push(p);
                }
                if next.len() > MAX_AREAS {
                    return Err(VbaError::new(1004));
                }
            }
            pieces = next;
            if pieces.is_empty() {
                break;
            }
        }
        if out.len().saturating_add(pieces.len()) > MAX_AREAS {
            return Err(VbaError::new(1004));
        }
        out.extend(pieces);
    }
    loop {
        let mut changed = false;
        'outer: for i in 0..out.len() {
            for j in i + 1..out.len() {
                charge(work)?;
                let (a, b) = (*out.get(i).ok_or(VbaError::new(1004))?, *out.get(j).ok_or(VbaError::new(1004))?);
                let same_rows = a.r1 == b.r1 && a.r2 == b.r2 && (a.c2 + 1 == b.c1 || b.c2 + 1 == a.c1);
                let same_cols = a.c1 == b.c1 && a.c2 == b.c2 && (a.r2 + 1 == b.r1 || b.r2 + 1 == a.r1);
                if a.sheet == b.sheet && (same_rows || same_cols) {
                    *out.get_mut(i).ok_or(VbaError::new(1004))? =
                        XlRange { r1: a.r1.min(b.r1), c1: a.c1.min(b.c1), r2: a.r2.max(b.r2), c2: a.c2.max(b.c2), ..a };
                    out.remove(j);
                    changed = true;
                    break 'outer;
                }
            }
        }
        if !changed {
            break;
        }
    }
    Ok(out)
}
impl Excel {
    pub(super) fn object_ranges(&self, o: &XlObj) -> R<Vec<XlRange>> {
        match o {
            XlObj::MultiRange(r) => Ok(r.as_ref().clone()),
            XlObj::Range(r) | XlObj::Rows(r) | XlObj::Columns(r) => Ok(vec![*r]),
            _ => Err(VbaError::new(13)),
        }
    }
    fn ranges_value(ranges: Vec<XlRange>) -> Value {
        match ranges.as_slice() {
            [] => Value::Nothing,
            [r] => object(XlObj::Range(*r)),
            _ => object(XlObj::MultiRange(ranges.into())),
        }
    }
    pub(super) fn combine_ranges(&self, method: &str, args: Args, named: &[(String, Value)]) -> R<Value> {
        let names: Vec<String> = (1..=30).map(|n| format!("Arg{n}")).collect();
        let refs: Vec<&str> = names.iter().map(String::as_str).collect();
        let args = bind(args, named, &refs, 2)?;
        let mut groups = Vec::new();
        let mut sheet = None;
        for (i, v) in args.iter().enumerate() {
            if matches!(v, Value::Missing) && i >= 2 {
                continue;
            }
            let Value::Object(crate::vba::value::Obj::Xl(o)) = v else {
                return Err(VbaError::new(13));
            };
            let ranges = self.object_ranges(o)?;
            for r in &ranges {
                if sheet.is_some_and(|s| s != r.sheet) {
                    return Err(VbaError::new(1004));
                }
                sheet = Some(r.sheet);
            }
            groups.push(ranges);
        }
        let mut work = MAX_WORK;
        let mut out = groups.first().cloned().ok_or(VbaError::new(449))?;
        if method == "union" {
            for g in groups.into_iter().skip(1) {
                if out.len().saturating_add(g.len()) > MAX_AREAS {
                    return Err(VbaError::new(1004));
                }
                out.extend(g);
            }
        } else {
            for g in groups.into_iter().skip(1) {
                let mut next = Vec::new();
                for a in &out {
                    for b in &g {
                        charge(&mut work)?;
                        if let Some(r) = intersection(*a, *b) {
                            next.push(r);
                        }
                        if next.len() > MAX_AREAS {
                            return Err(VbaError::new(1004));
                        }
                    }
                }
                out = next;
            }
        }
        Ok(Self::ranges_value(normalize(out, &mut work)?))
    }
    pub(super) fn range_object(&mut self, host: &mut dyn Host, sheet: usize, args: Args) -> R<XlObj> {
        if let [Value::Str(text)] = args {
            return self.range_text(host, sheet, text, 0);
        }
        self.range_arg(host, sheet, args).map(XlObj::Range)
    }
    pub(super) fn range_text(&mut self, host: &mut dyn Host, sheet: usize, text: &str, depth: usize) -> R<XlObj> {
        if text.len() > 65_536 || depth > 16 {
            return Err(VbaError::new(1004));
        }
        let text = text.trim().trim_start_matches('=');
        let mut quoted = false;
        let mut start = 0;
        let mut parts = Vec::new();
        for (i, c) in text.char_indices() {
            if c == '\'' {
                quoted = !quoted;
            }
            if c == ',' && !quoted {
                parts.push(text.get(start..i).ok_or(VbaError::new(1004))?);
                start = i + 1;
            }
        }
        if quoted {
            return Err(VbaError::new(1004));
        }
        parts.push(text.get(start..).ok_or(VbaError::new(1004))?);
        if parts.len() > MAX_AREAS {
            return Err(VbaError::new(1004));
        }
        let mut ranges = Vec::new();
        for part in parts {
            let part = part.trim();
            let r = if let Some((name, (r1, c1, r2, c2))) = parse_address(part) {
                // Keep the host spelling so runtime pinning can retain the worksheet UID.
                let canonical = self.sheet_names(host)?.into_iter().find(|n| n.eq_ignore_ascii_case(&name)).ok_or(VbaError::new(1004))?;
                XlObj::Range(XlRange { sheet: self.sheet_id(&canonical), r1, c1, r2, c2 })
            } else if let Some((r1, c1, r2, c2)) = parse_a1(part) {
                XlObj::Range(XlRange { sheet, r1, c1, r2, c2 })
            } else {
                let data = self.call_host(host, json!([{"p":"workbook"}]), "nameResolve", vec![json!({"sheet":self.sheets.get(sheet),"name":part})])?;
                let formula = data.get("refersTo").and_then(Json::as_str).ok_or(VbaError::new(1004))?;
                // Names are resolved in their defining sheet, or the caller's sheet for globals.
                let scope = data.get("sheet").and_then(Json::as_str).map(|n| self.sheet_id(n)).unwrap_or(sheet);
                self.range_text(host, scope, formula, depth + 1)?
            };
            let group = self.object_ranges(&r)?;
            if ranges.first().zip(group.first()).is_some_and(|(a, b): (&XlRange, &XlRange)| a.sheet != b.sheet) {
                return Err(VbaError::new(1004));
            }
            if ranges.len().saturating_add(group.len()) > MAX_AREAS {
                return Err(VbaError::new(1004));
            }
            ranges.extend(group);
        }
        let mut work = MAX_WORK;
        match Self::ranges_value(normalize(ranges, &mut work)?) {
            Value::Object(crate::vba::value::Obj::Xl(o)) => Ok(o),
            _ => Err(VbaError::new(1004)),
        }
    }
    pub(super) fn range_address(&mut self, host: &mut dyn Host, ranges: &[XlRange], args: Args, named: &[(String, Value)]) -> R<Value> {
        let a = bind(args, named, &["RowAbsolute", "ColumnAbsolute", "ReferenceStyle", "External", "RelativeTo"], 0)?;
        let boolean = |i: usize, default| a.get(i).filter(|v| !matches!(v, Value::Missing)).map(Value::to_bool).transpose().map(|v| v.unwrap_or(default));
        let (ra, ca, external) = (boolean(0, true)?, boolean(1, true)?, boolean(3, false)?);
        let style = a.get(2).filter(|v| !matches!(v, Value::Missing)).map(Value::to_i32).transpose()?.unwrap_or(1);
        if !matches!(style, 1 | -4150) {
            return Err(VbaError::new(1004));
        }
        let base = match a.get(4).filter(|v| !matches!(v, Value::Missing)) {
            Some(Value::Object(crate::vba::value::Obj::Xl(XlObj::Range(r)))) => *r,
            Some(_) => return Err(VbaError::new(13)),
            None => XlRange { sheet: 0, r1: 0, c1: 0, r2: 0, c2: 0 },
        };
        let book = if external {
            self.load(host, json!([{"p":"workbook"}]), &["name"])?.get("name").and_then(Json::as_str).ok_or(VbaError::new(1004))?.to_owned()
        } else {
            String::new()
        };
        let cell = |r: u32, c: u32| {
            if style == 1 {
                format!("{}{}{}{}", if ca { "$" } else { "" }, col_name(c), if ra { "$" } else { "" }, r + 1)
            } else {
                let coordinate = |letter, abs: bool, n: u32, base: u32| {
                    if abs {
                        format!("{letter}{}", n + 1)
                    } else {
                        let d = i64::from(n) - i64::from(base);
                        if d == 0 { format!("{letter}") } else { format!("{letter}[{d}]") }
                    }
                };
                format!("{}{}", coordinate('R', ra, r, base.r1), coordinate('C', ca, c, base.c1))
            }
        };
        let mut out = Vec::new();
        for r in ranges {
            let body = if style == 1 && r.r1 == 0 && r.r2 == MAX_ROWS - 1 {
                format!("{}{}:{}{}", if ca { "$" } else { "" }, col_name(r.c1), if ca { "$" } else { "" }, col_name(r.c2))
            } else if style == 1 && r.c1 == 0 && r.c2 == MAX_COLS - 1 {
                format!("{}{}:{}{}", if ra { "$" } else { "" }, r.r1 + 1, if ra { "$" } else { "" }, r.r2 + 1)
            } else if r.count() == 1 {
                cell(r.r1, r.c1)
            } else {
                format!("{}:{}", cell(r.r1, r.c1), cell(r.r2, r.c2))
            };
            let prefix = if external {
                let sheet = self.sheets.get(r.sheet).ok_or(VbaError::new(9))?;
                format!("'[{}]{}'!", book.replace('\'', "''"), sheet.replace('\'', "''"))
            } else {
                String::new()
            };
            out.push(format!("{prefix}{body}"));
        }
        Ok(Value::str(out.join(",")))
    }
    pub(super) fn areas_member(&self, ranges: &Rc<Vec<XlRange>>, p: &str, args: Args, named: &[(String, Value)]) -> R<Value> {
        let a = bind(args, named, if p == "item" { &["Index"] } else { &[] }, usize::from(p == "item"))?;
        match p {
            "count" => Ok(Value::Long(ranges.len() as i32)),
            "application" => Ok(object(XlObj::Application)),
            "parent" => Ok(object(XlObj::MultiRange(ranges.clone()))),
            "item" => {
                let i = a.first().ok_or(VbaError::new(449))?.to_i64()?.checked_sub(1).and_then(|i| usize::try_from(i).ok()).ok_or(VbaError::new(9))?;
                Ok(object(XlObj::Range(*ranges.get(i).ok_or(VbaError::new(9))?)))
            }
            _ => Err(VbaError::new(438)),
        }
    }
    pub(super) fn multi_member(&mut self, host: &mut dyn Host, ranges: &Rc<Vec<XlRange>>, p: &str, args: Args, named: &[(String, Value)]) -> R<Value> {
        let first = *ranges.first().ok_or(VbaError::new(1004))?;
        match p {
            "areas" => {
                if args.is_empty() && named.is_empty() {
                    Ok(object(XlObj::Areas(ranges.clone())))
                } else {
                    self.areas_member(ranges, "item", args, named)
                }
            }
            "count" | "countlarge" => {
                bind(args, named, &[], 0)?;
                Ok(Value::Double(ranges.iter().map(XlRange::count).sum::<u64>() as f64))
            }
            "hasformula" | "locked" | "formulahidden" => {
                bind(args, named, &[], 0)?;
                if p != "hasformula" && ranges.iter().map(XlRange::count).sum::<u64>() > super::MAX_CELLS {
                    return Err(VbaError::new(7));
                }
                let mut first = None;
                for range in ranges.iter() {
                    let value = self.range_member(host, *range, p, &[], &[])?;
                    if matches!(value, Value::Null) || first.as_ref().is_some_and(|v| v != &value) {
                        return Ok(Value::Null);
                    }
                    first = Some(value);
                }
                Ok(first.unwrap_or(Value::Null))
            }
            "address" | "addresslocal" => self.range_address(host, ranges, args, named),
            "font" | "interior" => {
                bind(args, named, &[], 0)?;
                Ok(object(if p == "font" { XlObj::MultiFont(ranges.clone()) } else { XlObj::MultiInterior(ranges.clone()) }))
            }
            "cells" if args.is_empty() && named.is_empty() => Ok(object(XlObj::MultiRange(ranges.clone()))),
            "offset" | "resize" | "entirerow" | "entirecolumn" => {
                let mut out = Vec::new();
                for r in ranges.iter() {
                    let Value::Object(crate::vba::value::Obj::Xl(o)) = self.range_member(host, *r, p, args, named)? else { return Err(VbaError::new(1004)) };
                    out.extend(self.object_ranges(&o)?);
                }
                let mut work = MAX_WORK;
                Ok(Self::ranges_value(normalize(out, &mut work)?))
            }
            "clear" | "clearcontents" | "clearformats" | "merge" | "unmerge" => {
                for r in ranges.iter() {
                    self.range_member(host, *r, p, args, named)?;
                }
                Ok(Value::Empty)
            }
            // These operations cannot safely be reduced to the first area.
            "copy" | "cut" | "pastespecial" | "sort" | "autofilter" | "insert" | "delete" | "select" | "activate" | "find" | "findnext" | "findprevious"
            | "specialcells" => Err(VbaError::with(1004, "This operation requires a single area")),
            _ => self.range_member(host, first, p, args, named),
        }
    }
    pub(super) fn multi_format_member(
        &mut self,
        host: &mut dyn Host,
        ranges: &Rc<Vec<XlRange>>,
        font: bool,
        p: &str,
        args: Args,
        named: &[(String, Value)],
    ) -> R<Value> {
        if p == "application" {
            bind(args, named, &[], 0)?;
            return Ok(object(XlObj::Application));
        }
        if p == "parent" {
            bind(args, named, &[], 0)?;
            return Ok(Self::ranges_value(ranges.as_ref().clone()));
        }
        let mut out: Option<Value> = None;
        for r in ranges.iter() {
            let v = self.member(host, &if font { XlObj::Font(*r) } else { XlObj::Interior(*r) }, p, args, named)?;
            if let Some(old) = &out {
                if old != &v {
                    return Ok(Value::Null);
                }
            } else {
                out = Some(v);
            }
        }
        out.ok_or(VbaError::new(1004))
    }
}
