//! Defined names and filter objects, backed by the host workbook rather than cached snapshots.
use super::operations::bind;
use super::{Args, Excel, Host, Json, R, Value, VbaError, XlObj, json};
use crate::vba::value::{Array, Obj};
fn obj(o: XlObj) -> Value {
    Value::Object(Obj::Xl(o))
}
impl Excel {
    fn names_data(&mut self, host: &mut dyn Host) -> R<Vec<Json>> {
        let v = self.call_host(host, json!([{"p":"workbook"}]), "namesList", Vec::new())?;
        v.as_array().filter(|a| a.len() <= 65_536).cloned().ok_or(VbaError::new(1004))
    }
    fn name_object(&mut self, v: &Json) -> R<Value> {
        let sheet = v.get("sheet").and_then(Json::as_str).map(|s| self.sheet_id(s));
        let name = v.get("name").and_then(Json::as_str).ok_or(VbaError::new(1004))?;
        Ok(obj(XlObj::DefinedName { sheet, name: name.into() }))
    }
    pub(super) fn name_items(&mut self, host: &mut dyn Host, scope: Option<usize>) -> R<Vec<Value>> {
        let name = scope.map(|s| self.sheets.get(s).cloned().ok_or(VbaError::new(9))).transpose()?;
        let mut out = Vec::new();
        for v in self.names_data(host)? {
            if name.as_ref().is_none_or(|n| v.get("sheet").and_then(Json::as_str).is_some_and(|s| n.eq_ignore_ascii_case(s))) {
                out.push(self.name_object(&v)?);
            }
        }
        Ok(out)
    }
    pub(super) fn names_member(&mut self, host: &mut dyn Host, scope: Option<usize>, args: Args, named: &[(String, Value)]) -> R<Value> {
        if args.is_empty() && named.is_empty() { Ok(obj(XlObj::Names(scope))) } else { self.collection_member(host, &XlObj::Names(scope), "item", args, named) }
    }
    fn find_name(&mut self, host: &mut dyn Host, scope: Option<usize>, name: &str) -> R<Json> {
        let sheet = scope.map(|s| self.sheets.get(s).cloned().ok_or(VbaError::new(9))).transpose()?;
        self.names_data(host)?
            .into_iter()
            .find(|n| {
                n.get("name").and_then(Json::as_str).is_some_and(|s| s.eq_ignore_ascii_case(name)) && n.get("sheet").and_then(Json::as_str) == sheet.as_deref()
            })
            .ok_or(VbaError::new(1004))
    }
    pub(super) fn filter_data(&mut self, host: &mut dyn Host, sheet: usize) -> R<Json> {
        self.call_host(host, self.sheet_path(sheet), "filterInfo", Vec::new())
    }
    pub(super) fn collection_member(&mut self, host: &mut dyn Host, o: &XlObj, p: &str, args: Args, named: &[(String, Value)]) -> R<Value> {
        if p == "application" {
            bind(args, named, &[], 0)?;
            return Ok(obj(XlObj::Application));
        }
        if p == "parent" {
            bind(args, named, &[], 0)?;
            return Ok(obj(match o {
                XlObj::Names(Some(s)) => XlObj::Worksheet(*s),
                XlObj::Names(None) | XlObj::DefinedName { .. } => XlObj::Workbook,
                XlObj::AutoFilter(s) => XlObj::Worksheet(*s),
                XlObj::Filters(s) => XlObj::AutoFilter(*s),
                XlObj::Filter(s, _) => XlObj::Filters(*s),
                _ => return Err(VbaError::new(438)),
            }));
        }
        match o {
            XlObj::Names(scope) => {
                match p {
                    "count" => {
                        bind(args, named, &[], 0)?;
                        Ok(Value::Long(self.name_items(host, *scope)?.len() as i32))
                    }
                    "item" => {
                        let a = bind(args, named, &["Index", "IndexLocal", "RefersTo"], 1)?;
                        if a.iter().skip(1).any(|v| !matches!(v, Value::Missing)) {
                            return Err(VbaError::new(1004));
                        }
                        let items = self.name_items(host, *scope)?;
                        match a.first().ok_or(VbaError::new(449))? {
                            Value::Str(name) => {
                                // Workbook.Names includes qualified worksheet-local names.
                                let qualified = name.rsplit_once('!').map(|(s, n)| (s.trim_matches('\'').replace("''", "'"), n));
                                for v in items {
                                    if let Value::Object(Obj::Xl(XlObj::DefinedName { sheet, name: n })) = &v {
                                        let matches = if let Some((s, k)) = &qualified {
                                            n.eq_ignore_ascii_case(k) && sheet.and_then(|i| self.sheets.get(i)).is_some_and(|n| n.eq_ignore_ascii_case(s))
                                        } else {
                                            n.eq_ignore_ascii_case(name) && (scope.is_some() || sheet.is_none())
                                        };
                                        if matches {
                                            return Ok(v);
                                        }
                                    }
                                }
                                Err(VbaError::new(1004))
                            }
                            v => {
                                let i = v.to_i64()?.checked_sub(1).and_then(|i| usize::try_from(i).ok()).ok_or(VbaError::new(9))?;
                                items.get(i).cloned().ok_or(VbaError::new(9))
                            }
                        }
                    }
                    "add" => {
                        let a = bind(
                            args,
                            named,
                            &[
                                "Name",
                                "RefersTo",
                                "Visible",
                                "MacroType",
                                "ShortcutKey",
                                "Category",
                                "NameLocal",
                                "RefersToLocal",
                                "CategoryLocal",
                                "RefersToR1C1",
                                "RefersToR1C1Local",
                            ],
                            2,
                        )?;
                        if a.iter().skip(3).enumerate().any(|(i, v)| !(matches!(v, Value::Missing) || i == 0 && v.to_i32().ok() == Some(3))) {
                            return Err(VbaError::with(1004, "Macro and localized/R1C1 names are not supported"));
                        }
                        let name = a.first().ok_or(VbaError::new(449))?.to_str()?;
                        let refers = a.get(1).ok_or(VbaError::new(449))?.to_str()?;
                        let visible = a.get(2).filter(|v| !matches!(v, Value::Missing)).map(Value::to_bool).transpose()?.unwrap_or(true);
                        let sheet = scope.map(|s| self.sheets.get(s).cloned().ok_or(VbaError::new(9))).transpose()?;
                        let v = self.call_host(
                            host,
                            json!([{"p":"workbook"}]),
                            "namePut",
                            vec![json!({"name":name,"sheet":sheet,"refersTo":refers,"visible":visible,"comment":""})],
                        )?;
                        self.forget();
                        self.name_object(&v)
                    }
                    _ => Err(VbaError::new(438)),
                }
            }
            XlObj::DefinedName { sheet, name } => {
                bind(args, named, &[], 0)?;
                let v = self.find_name(host, *sheet, name)?;
                match p {
                    "name" | "namelocal" => {
                        let n = v.get("name").and_then(Json::as_str).ok_or(VbaError::new(1004))?;
                        Ok(Value::str(if let Some(s) = v.get("sheet").and_then(Json::as_str) { format!("'{}'!{n}", s.replace('\'', "''")) } else { n.into() }))
                    }
                    "refersto" | "referstolocal" => Ok(Value::str(v.get("refersTo").and_then(Json::as_str).ok_or(VbaError::new(1004))?)),
                    "visible" => Ok(Value::Bool(v.get("visible").and_then(Json::as_bool).ok_or(VbaError::new(1004))?)),
                    "comment" => Ok(Value::str(v.get("comment").and_then(Json::as_str).unwrap_or(""))),
                    "referstorange" => {
                        let formula = v.get("refersTo").and_then(Json::as_str).ok_or(VbaError::new(1004))?;
                        let s = match sheet {
                            Some(s) => *s,
                            None => self.active_sheet(host)?,
                        };
                        Ok(obj(self.range_text(host, s, formula, 0)?))
                    }
                    "delete" => {
                        self.call_host(host, json!([{"p":"workbook"}]), "nameDelete", vec![v])?;
                        self.forget();
                        Ok(Value::Empty)
                    }
                    _ => Err(VbaError::new(438)),
                }
            }
            XlObj::AutoFilter(s) => {
                let v = self.filter_data(host, *s)?;
                if v.is_null() {
                    return Err(VbaError::new(1004));
                }
                match p {
                    "range" => {
                        bind(args, named, &[], 0)?;
                        let address = v.get("range").ok_or(VbaError::new(1004))?;
                        self.range_result(address)
                    }
                    "filters" => {
                        if args.is_empty() && named.is_empty() {
                            Ok(obj(XlObj::Filters(*s)))
                        } else {
                            self.collection_member(host, &XlObj::Filters(*s), "item", args, named)
                        }
                    }
                    "filtermode" => {
                        bind(args, named, &[], 0)?;
                        Ok(Value::Bool(v.get("filterMode").and_then(Json::as_bool).ok_or(VbaError::new(1004))?))
                    }
                    "showalldata" | "applyfilter" => {
                        bind(args, named, &[], 0)?;
                        self.call_host(host, self.sheet_path(*s), if p == "showalldata" { "showalldata" } else { "reapplyfilter" }, Vec::new())?;
                        self.forget();
                        Ok(Value::Empty)
                    }
                    _ => Err(VbaError::new(438)),
                }
            }
            XlObj::Filters(s) => {
                let a = bind(args, named, if p == "item" { &["Index"] } else { &[] }, usize::from(p == "item"))?;
                let v = self.filter_data(host, *s)?;
                let filters = v.get("filters").and_then(Json::as_array).ok_or(VbaError::new(1004))?;
                match p {
                    "count" => Ok(Value::Long(filters.len() as i32)),
                    "item" => {
                        let i = a
                            .first()
                            .ok_or(VbaError::new(449))?
                            .to_i64()?
                            .checked_sub(1)
                            .and_then(|i| usize::try_from(i).ok())
                            .filter(|i| *i < filters.len())
                            .ok_or(VbaError::new(9))?;
                        Ok(obj(XlObj::Filter(*s, i as u32)))
                    }
                    _ => Err(VbaError::new(438)),
                }
            }
            XlObj::Filter(s, i) => {
                bind(args, named, &[], 0)?;
                let v = self.filter_data(host, *s)?;
                let f = v.get("filters").and_then(Json::as_array).and_then(|a| a.get(*i as usize)).ok_or(VbaError::new(1004))?;
                match p {
                    "on" => Ok(Value::Bool(f.get("on").and_then(Json::as_bool).ok_or(VbaError::new(1004))?)),
                    "operator" => Ok(Value::Long(f.get("operator").and_then(Json::as_i64).and_then(|n| i32::try_from(n).ok()).ok_or(VbaError::new(1004))?)),
                    "criteria1" | "criteria2" => {
                        let key = if p == "criteria1" { "criteria1" } else { "criteria2" };
                        let v = f.get(key).filter(|v| !v.is_null()).ok_or(VbaError::new(1004))?;
                        if let Some(a) = v.as_array() {
                            Ok(Value::Array(std::rc::Rc::new(std::cell::RefCell::new({
                                let mut result = Array::new(vec![(0, a.len() as i64 - 1)])?;
                                result.data = a.iter().map(super::to_value).collect();
                                result
                            }))))
                        } else {
                            Ok(super::to_value(v))
                        }
                    }
                    _ => Err(VbaError::new(438)),
                }
            }
            _ => Err(VbaError::new(438)),
        }
    }
    pub(super) fn assign_name(&mut self, host: &mut dyn Host, sheet: Option<usize>, name: &str, p: &str, args: Args, value: &Value) -> R<()> {
        if !args.is_empty() {
            return Err(VbaError::new(450));
        }
        let mut v = self.find_name(host, sheet, name)?;
        let (key, val) = match p {
            "refersto" | "referstolocal" => ("refersTo", json!(value.to_str()?)),
            "comment" => ("comment", json!(value.to_str()?)),
            "visible" => ("visible", json!(value.to_bool()?)),
            _ => return Err(VbaError::new(438)),
        };
        v.as_object_mut().ok_or(VbaError::new(1004))?.insert(key.into(), val);
        self.call_host(host, json!([{"p":"workbook"}]), "namePut", vec![v])?;
        self.forget();
        Ok(())
    }
}
