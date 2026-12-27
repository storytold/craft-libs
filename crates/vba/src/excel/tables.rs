//! Table objects use host identities; positional row/column handles carry a shape lease.
use super::operations::bind;
use super::{Args, Excel, Host, Json, R, Value, VbaError, XlObj, json};
use crate::vba::value::{Array, Obj};
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TableKind {
    Object,
    Rows,
    Columns,
    Row,
    Column,
    AutoFilter,
    Filters,
    Filter,
}
impl TableKind {
    pub fn tag(self) -> &'static str {
        match self {
            Self::Object => "object",
            Self::Rows => "rows",
            Self::Columns => "columns",
            Self::Row => "row",
            Self::Column => "column",
            Self::AutoFilter => "autofilter",
            Self::Filters => "filters",
            Self::Filter => "filter",
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "object" => Self::Object,
            "rows" => Self::Rows,
            "columns" => Self::Columns,
            "row" => Self::Row,
            "column" => Self::Column,
            "autofilter" => Self::AutoFilter,
            "filters" => Self::Filters,
            "filter" => Self::Filter,
            _ => return None,
        })
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TableRef {
    pub sheet: usize,
    pub uid: u64,
    pub kind: TableKind,
    pub index: u32,
    pub shape: u64,
}
impl TableRef {
    pub fn type_name(self) -> &'static str {
        match self.kind {
            TableKind::Object => "ListObject",
            TableKind::Rows => "ListRows",
            TableKind::Columns => "ListColumns",
            TableKind::Row => "ListRow",
            TableKind::Column => "ListColumn",
            TableKind::AutoFilter => "AutoFilter",
            TableKind::Filters => "Filters",
            TableKind::Filter => "Filter",
        }
    }
}
fn obj(x: XlObj) -> Value {
    Value::Object(Obj::Xl(x))
}
fn present(v: &&Value) -> bool {
    !matches!(v, Value::Missing)
}
impl Excel {
    pub(super) fn table_call(&mut self, host: &mut dyn Host, sheet: usize, params: Json) -> R<Json> {
        self.call_host(host, self.sheet_path(sheet), "tables", vec![params])
    }
    pub(super) fn table_ref(&self, sheet: usize, v: &Json, kind: TableKind, index: u32) -> R<TableRef> {
        let id = |key: &str| v.get(key).and_then(Json::as_str).and_then(|s| s.parse::<u64>().ok()).filter(|n| *n > 0).ok_or(VbaError::new(1004));
        Ok(TableRef {
            sheet,
            uid: id("uid")?,
            kind,
            index,
            shape: id(if matches!(kind, TableKind::Column | TableKind::Filter) { "columnShape" } else { "shape" })?,
        })
    }
    fn table_info(&mut self, host: &mut dyn Host, t: TableRef) -> R<Json> {
        self.table_call(host,t.sheet,json!({"op":"get","uid":t.uid.to_string(),"columnLease":matches!(t.kind,TableKind::Column|TableKind::Filter),"lease":if matches!(t.kind,TableKind::Row|TableKind::Column|TableKind::Filter){Some(t.shape.to_string())}else{None}}))
    }
    pub(super) fn list_objects(&mut self, host: &mut dyn Host, sheet: usize, args: Args, named: &[(String, Value)]) -> R<Value> {
        if args.is_empty() && named.is_empty() { Ok(obj(XlObj::ListObjects(sheet))) } else { self.list_objects_member(host, sheet, "item", args, named) }
    }
    pub(super) fn list_objects_member(&mut self, host: &mut dyn Host, sheet: usize, p: &str, args: Args, named: &[(String, Value)]) -> R<Value> {
        if p == "application" {
            bind(args, named, &[], 0)?;
            return Ok(obj(XlObj::Application));
        }
        if p == "parent" {
            bind(args, named, &[], 0)?;
            return Ok(obj(XlObj::Worksheet(sheet)));
        }
        if p == "add" {
            let a = bind(args, named, &["SourceType", "Source", "LinkSource", "XlListObjectHasHeaders", "Destination", "TableStyleName"], 0)?;
            let source_type = a.first().filter(present).map(Value::to_i32).transpose()?.unwrap_or(1);
            if source_type != 1 || a.get(2).is_some_and(|v| !matches!(v, Value::Missing)) {
                return Err(VbaError::with(1004, "Only worksheet range tables (xlSrcRange) are supported"));
            }
            let source = match a.get(1).filter(present) {
                Some(Value::Object(Obj::Xl(XlObj::Range(r)))) if r.sheet == sheet => Some(self.range_path(r)),
                Some(_) => return Err(VbaError::new(1004)),
                None => None,
            };
            let header = a.get(3).filter(present).map(Value::to_i32).transpose()?.unwrap_or(0);
            if !matches!(header, 0..=2) {
                return Err(VbaError::new(1004));
            }
            let style = a.get(5).filter(present).map(Value::to_str).transpose()?;
            let v = self.table_call(host, sheet, json!({"op":"add","source":source,"header":header,"style":style}))?;
            self.forget();
            return Ok(obj(XlObj::Table(self.table_ref(sheet, &v, TableKind::Object, 0)?)));
        }
        let a = bind(args, named, if p == "item" { &["Index"] } else { &[] }, usize::from(p == "item"))?;
        let data = self.table_call(host, sheet, json!({"op":"list"}))?;
        let list = data.as_array().ok_or(VbaError::new(1004))?;
        match p {
            "count" => Ok(Value::Long(list.len() as i32)),
            "item" => {
                let key = a.first().ok_or(VbaError::new(449))?;
                let v = match key {
                    Value::Str(n) => list.iter().find(|v| v.get("name").and_then(Json::as_str).is_some_and(|s| s.eq_ignore_ascii_case(n))),
                    v => v.to_i64()?.checked_sub(1).and_then(|n| usize::try_from(n).ok()).and_then(|i| list.get(i)),
                }
                .ok_or(VbaError::new(9))?;
                Ok(obj(XlObj::Table(self.table_ref(sheet, v, TableKind::Object, 0)?)))
            }
            _ => Err(VbaError::new(438)),
        }
    }
    fn table_range(&mut self, v: &Json, key: &str) -> R<Value> {
        self.range_result(v.get(key).ok_or(VbaError::new(1004))?)
    }
    fn table_index(&self, info: &Json, kind: TableKind, v: &Value, add: bool) -> R<u32> {
        let cols = info.get("columns").and_then(Json::as_array).ok_or(VbaError::new(1004))?;
        let count = if kind == TableKind::Rows { info.get("rows").and_then(Json::as_u64).ok_or(VbaError::new(1004))? } else { cols.len() as u64 };
        let i = match v {
            Value::Str(s) if kind != TableKind::Rows => cols
                .iter()
                .position(|c| c.get("name").and_then(Json::as_str).is_some_and(|n| n.eq_ignore_ascii_case(s)))
                .map(|n| n as i64 + 1)
                .ok_or(VbaError::new(9))?,
            _ => v.to_i64()?,
        };
        if i < 1 || i as u64 > count + u64::from(add) {
            return Err(VbaError::new(9));
        }
        Ok(i as u32 - 1)
    }
    pub(super) fn table_member(&mut self, host: &mut dyn Host, t: TableRef, p: &str, args: Args, named: &[(String, Value)]) -> R<Value> {
        let info = self.table_info(host, t)?;
        if p == "application" {
            bind(args, named, &[], 0)?;
            return Ok(obj(XlObj::Application));
        }
        if p == "parent" {
            bind(args, named, &[], 0)?;
            return Ok(match t.kind {
                TableKind::Object => obj(XlObj::Worksheet(t.sheet)),
                TableKind::Row | TableKind::Column => obj(XlObj::Table(TableRef { kind: TableKind::Object, index: 0, ..t })),
                TableKind::Filter => obj(XlObj::Table(TableRef { kind: TableKind::Filters, index: 0, ..t })),
                TableKind::Filters => obj(XlObj::Table(TableRef { kind: TableKind::AutoFilter, index: 0, ..t })),
                _ => obj(XlObj::Table(TableRef { kind: TableKind::Object, index: 0, ..t })),
            });
        }
        match t.kind {
            TableKind::Object => match p {
                "listrows" | "listcolumns" | "autofilter" => {
                    let kind = match p {
                        "listrows" => TableKind::Rows,
                        "listcolumns" => TableKind::Columns,
                        _ => TableKind::AutoFilter,
                    };
                    let child = self.table_ref(t.sheet, &info, kind, 0)?;
                    if args.is_empty() && named.is_empty() { Ok(obj(XlObj::Table(child))) } else { self.table_member(host, child, "item", args, named) }
                }
                "range" | "databodyrange" | "headerrowrange" | "totalsrowrange" => {
                    bind(args, named, &[], 0)?;
                    self.table_range(&info, p)
                }
                "name" | "displayname" | "tablestyle" => {
                    bind(args, named, &[], 0)?;
                    Ok(Value::str(info.get(if p == "displayname" { "name" } else { p }).and_then(Json::as_str).ok_or(VbaError::new(1004))?))
                }
                "showtotals"
                | "showheaders"
                | "showautofilter"
                | "showtablestylerowstripes"
                | "showtablestylecolumnstripes"
                | "showtablestylefirstcolumn"
                | "showtablestylelastcolumn" => {
                    bind(args, named, &[], 0)?;
                    Ok(Value::Bool(info.get(p).and_then(Json::as_bool).ok_or(VbaError::new(1004))?))
                }
                "sourcetype" => {
                    bind(args, named, &[], 0)?;
                    Ok(Value::Long(info.get("sourcetype").and_then(Json::as_i64).ok_or(VbaError::new(1004))? as i32))
                }
                "index" => {
                    bind(args, named, &[], 0)?;
                    Ok(Value::Long(info.get("index").and_then(Json::as_i64).ok_or(VbaError::new(1004))? as i32))
                }
                "resize" => {
                    let a = bind(args, named, &["Range"], 1)?;
                    let Some(Value::Object(Obj::Xl(XlObj::Range(r)))) = a.first() else { return Err(VbaError::new(13)) };
                    if r.sheet != t.sheet {
                        return Err(VbaError::new(1004));
                    }
                    self.table_call(host, t.sheet, json!({"op":"resize","uid":t.uid.to_string(),"range":self.range_path(r)}))?;
                    self.forget();
                    Ok(Value::Empty)
                }
                "delete" | "unlist" => {
                    bind(args, named, &[], 0)?;
                    self.table_call(host, t.sheet, json!({"op":p,"uid":t.uid.to_string()}))?;
                    self.forget();
                    Ok(Value::Empty)
                }
                _ => Err(VbaError::new(438)),
            },
            TableKind::Rows | TableKind::Columns | TableKind::Filters => {
                let cols = info.get("columns").and_then(Json::as_array).ok_or(VbaError::new(1004))?;
                let n = if t.kind == TableKind::Rows { info.get("rows").and_then(Json::as_u64).ok_or(VbaError::new(1004))? } else { cols.len() as u64 };
                if p == "count" {
                    bind(args, named, &[], 0)?;
                    return Ok(Value::Long(n as i32));
                }
                if p == "add" && t.kind != TableKind::Filters {
                    let a = bind(args, named, if t.kind == TableKind::Rows { &["Position", "AlwaysInsert"] } else { &["Position"] }, 0)?;
                    let i = match a.first().filter(present) {
                        Some(v) => self.table_index(&info, t.kind, v, true)?,
                        None => n as u32,
                    };
                    let insert = a.get(1).filter(present).map(Value::to_bool).transpose()?.unwrap_or(true);
                    let v = self.table_call(
                        host,
                        t.sheet,
                        json!({"op":if t.kind==TableKind::Rows{"rowAdd"}else{"columnAdd"},"uid":t.uid.to_string(),"index":i,"alwaysInsert":insert}),
                    )?;
                    self.forget();
                    return Ok(obj(XlObj::Table(self.table_ref(
                        t.sheet,
                        &v,
                        if t.kind == TableKind::Rows { TableKind::Row } else { TableKind::Column },
                        i,
                    )?)));
                }
                if p != "item" {
                    return Err(VbaError::new(438));
                }
                let a = bind(args, named, &["Index"], 1)?;
                let i = self.table_index(&info, t.kind, a.first().ok_or(VbaError::new(449))?, false)?;
                Ok(obj(XlObj::Table(self.table_ref(
                    t.sheet,
                    &info,
                    match t.kind {
                        TableKind::Rows => TableKind::Row,
                        TableKind::Filters => TableKind::Filter,
                        _ => TableKind::Column,
                    },
                    i,
                )?)))
            }
            TableKind::Row | TableKind::Column => {
                let cols = info.get("columns").and_then(Json::as_array).ok_or(VbaError::new(1004))?;
                if (t.kind == TableKind::Column && t.index as usize >= cols.len())
                    || (t.kind == TableKind::Row && u64::from(t.index) >= info.get("rows").and_then(Json::as_u64).unwrap_or(0))
                {
                    return Err(VbaError::new(1004));
                }
                match p {
                    "index" => {
                        bind(args, named, &[], 0)?;
                        Ok(Value::Long(t.index as i32 + 1))
                    }
                    "name" if t.kind == TableKind::Column => {
                        bind(args, named, &[], 0)?;
                        Ok(Value::str(cols.get(t.index as usize).and_then(|v| v.get("name")).and_then(Json::as_str).ok_or(VbaError::new(1004))?))
                    }
                    "totalscalculation" if t.kind == TableKind::Column => {
                        bind(args, named, &[], 0)?;
                        Ok(Value::Long(cols.get(t.index as usize).and_then(|v| v.get("totals")).and_then(Json::as_i64).ok_or(VbaError::new(1004))? as i32))
                    }
                    "range" | "databodyrange" | "totalsrowrange" => {
                        bind(args, named, &[], 0)?;
                        if t.kind == TableKind::Row && p != "range" {
                            return Err(VbaError::new(438));
                        }
                        let v=self.table_call(host,t.sheet,json!({"op":"memberRange","uid":t.uid.to_string(),"lease":t.shape.to_string(),"columnLease":t.kind==TableKind::Column,"row":t.kind==TableKind::Row,"index":t.index,"property":p}))?;
                        self.range_result(&v)
                    }
                    "delete" => {
                        bind(args, named, &[], 0)?;
                        self.table_call(host,t.sheet,json!({"op":if t.kind==TableKind::Row{"rowDelete"}else{"columnDelete"},"uid":t.uid.to_string(),"lease":t.shape.to_string(),"columnLease":t.kind==TableKind::Column,"index":t.index}))?;
                        self.forget();
                        Ok(Value::Empty)
                    }
                    _ => Err(VbaError::new(438)),
                }
            }
            TableKind::AutoFilter => match p {
                "range" => {
                    bind(args, named, &[], 0)?;
                    self.table_range(&info, "autofilterrange")
                }
                "filtermode" => {
                    bind(args, named, &[], 0)?;
                    Ok(Value::Bool(info.get("filtermode").and_then(Json::as_bool).ok_or(VbaError::new(1004))?))
                }
                "filters" => {
                    let c = TableRef { kind: TableKind::Filters, ..t };
                    if args.is_empty() && named.is_empty() { Ok(obj(XlObj::Table(c))) } else { self.table_member(host, c, "item", args, named) }
                }
                "showalldata" | "applyfilter" => {
                    bind(args, named, &[], 0)?;
                    self.table_call(host, t.sheet, json!({"op":p,"uid":t.uid.to_string()}))?;
                    self.forget();
                    Ok(Value::Empty)
                }
                _ => Err(VbaError::new(438)),
            },
            TableKind::Filter => {
                bind(args, named, &[], 0)?;
                let f = info.get("filters").and_then(Json::as_array).and_then(|a| a.get(t.index as usize)).ok_or(VbaError::new(1004))?;
                let v = f.get(p).ok_or(VbaError::new(1004))?;
                if v.is_null() {
                    return Err(VbaError::new(1004));
                }
                if let Some(a) = v.as_array() {
                    let mut array = Array::new(vec![(0, a.len() as i64 - 1)])?;
                    array.data = a.iter().map(super::to_value).collect();
                    Ok(Value::Array(std::rc::Rc::new(std::cell::RefCell::new(array))))
                } else {
                    Ok(super::to_value(v))
                }
            }
        }
    }
    pub(super) fn assign_table(&mut self, host: &mut dyn Host, t: TableRef, p: &str, args: Args, value: &Value) -> R<()> {
        if !args.is_empty() {
            return Err(VbaError::new(450));
        }
        let valid = match t.kind {
            TableKind::Object => matches!(
                p,
                "name"
                    | "displayname"
                    | "tablestyle"
                    | "showtotals"
                    | "showheaders"
                    | "showautofilter"
                    | "showtablestylerowstripes"
                    | "showtablestylecolumnstripes"
                    | "showtablestylefirstcolumn"
                    | "showtablestylelastcolumn"
            ),
            TableKind::Column => matches!(p, "name" | "totalscalculation"),
            _ => false,
        };
        if !valid {
            return Err(VbaError::new(438));
        }
        let v = if p.starts_with("show") {
            json!(value.to_bool()?)
        } else if p == "totalscalculation" {
            json!(value.to_i32()?)
        } else {
            json!(value.to_str()?)
        };
        self.table_call(host,t.sheet,json!({"op":"set","uid":t.uid.to_string(),"columnLease":t.kind==TableKind::Column,"lease":if t.kind==TableKind::Column{Some(t.shape.to_string())}else{None},"column":if t.kind==TableKind::Column{Some(t.index)}else{None},"property":p,"value":v}))?;
        self.forget();
        Ok(())
    }
    pub(super) fn table_items(&mut self, host: &mut dyn Host, o: &XlObj) -> R<Vec<Value>> {
        match o {
            XlObj::ListObjects(s) => {
                let data = self.table_call(host, *s, json!({"op":"list"}))?;
                data.as_array().ok_or(VbaError::new(1004))?.iter().map(|v| self.table_ref(*s, v, TableKind::Object, 0).map(|t| obj(XlObj::Table(t)))).collect()
            }
            XlObj::Table(t) if matches!(t.kind, TableKind::Rows | TableKind::Columns | TableKind::Filters) => {
                let data = self.table_info(host, *t)?;
                let n = if t.kind == TableKind::Rows {
                    data.get("rows").and_then(Json::as_u64).ok_or(VbaError::new(1004))?
                } else {
                    data.get("columns").and_then(Json::as_array).ok_or(VbaError::new(1004))?.len() as u64
                };
                if n > 100_000 {
                    return Err(VbaError::new(7));
                }
                let kind = match t.kind {
                    TableKind::Rows => TableKind::Row,
                    TableKind::Filters => TableKind::Filter,
                    _ => TableKind::Column,
                };
                (0..n).map(|i| self.table_ref(t.sheet, &data, kind, i as u32).map(|t| obj(XlObj::Table(t)))).collect()
            }
            _ => Err(VbaError::new(438)),
        }
    }
}
