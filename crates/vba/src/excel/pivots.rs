//! VBA PivotCaches, PivotTables, PivotFields and PivotItems backed by the host's native PivotTable model.
use std::cell::{Cell, RefCell};
use std::rc::Rc;

use super::{
    Args, Excel, Host, Json, R, Value, VbaError, XlObj, XlRange, json,
    operations::{bind, put},
    to_value,
};
use crate::vba::value::Obj;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PivotCacheRef(Rc<PivotCacheState>);

// VBA Set copies the reference. In particular, the original pending cache and its
// aliases must acquire the same native identity on the first successful creation.
#[derive(Debug, PartialEq, Eq)]
struct PivotCacheState {
    /// Native PivotTable id when bound to an existing table, or 0 for a pending cache from `PivotCaches.Create`.
    id: Cell<u32>,
    source: RefCell<Rc<str>>,
}

impl PivotCacheRef {
    pub(crate) fn new(id: u32, source: &str) -> Self {
        Self(Rc::new(PivotCacheState { id: Cell::new(id), source: RefCell::new(Rc::from(source)) }))
    }

    pub(crate) fn id(&self) -> u32 {
        self.0.id.get()
    }

    pub(crate) fn source(&self) -> Rc<str> {
        self.0.source.borrow().clone()
    }

    fn accept_source(&self, reply: &Json) -> R<Rc<str>> {
        let source = field(reply, "source").as_str().filter(|s| !s.is_empty()).ok_or(VbaError::new(1004))?;
        let source = Rc::<str>::from(source);
        self.0.source.replace(source.clone());
        Ok(source)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PivotKindRef {
    Table,
    Fields,
    RowFields,
    ColumnFields,
    PageFields,
    DataFields,
    HiddenFields,
    VisibleFields,
    CalculatedFields,
    Field,
    DataField,
    Items,
    Item,
}

impl PivotKindRef {
    pub fn tag(self) -> &'static str {
        match self {
            Self::Table => "table",
            Self::Fields => "fields",
            Self::RowFields => "rowfields",
            Self::ColumnFields => "columnfields",
            Self::PageFields => "pagefields",
            Self::DataFields => "datafields",
            Self::HiddenFields => "hiddenfields",
            Self::VisibleFields => "visiblefields",
            Self::CalculatedFields => "calculatedfields",
            Self::Field => "field",
            Self::DataField => "datafield",
            Self::Items => "items",
            Self::Item => "item",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "table" => Self::Table,
            "fields" => Self::Fields,
            "rowfields" => Self::RowFields,
            "columnfields" => Self::ColumnFields,
            "pagefields" => Self::PageFields,
            "datafields" => Self::DataFields,
            "hiddenfields" => Self::HiddenFields,
            "visiblefields" => Self::VisibleFields,
            "calculatedfields" => Self::CalculatedFields,
            "field" => Self::Field,
            "datafield" => Self::DataField,
            "items" => Self::Items,
            "item" => Self::Item,
            _ => return None,
        })
    }

    pub fn type_name(self) -> &'static str {
        match self {
            Self::Table => "PivotTable",
            Self::Fields | Self::RowFields | Self::ColumnFields | Self::PageFields | Self::DataFields | Self::HiddenFields | Self::VisibleFields => {
                "PivotFields"
            }
            Self::CalculatedFields => "CalculatedFields",
            Self::Field | Self::DataField => "PivotField",
            Self::Items => "PivotItems",
            Self::Item => "PivotItem",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PivotRef {
    pub sheet: usize,
    pub id: u32,
    pub kind: PivotKindRef,
    pub field: Rc<str>,
    pub item: Rc<str>,
}

fn object(o: XlObj) -> Value {
    Value::Object(Obj::Xl(o))
}

fn field<'a>(v: &'a Json, key: &str) -> &'a Json {
    v.get(key).unwrap_or(&Json::Null)
}

fn long(v: &Json) -> R<Value> {
    v.as_i64().and_then(|n| i32::try_from(n).ok()).map(Value::Long).ok_or(VbaError::new(1004))
}

fn u32_id(v: &Json) -> R<u32> {
    v.as_u64().and_then(|n| u32::try_from(n).ok()).filter(|n| *n > 0).ok_or(VbaError::new(1004))
}

fn encode_source_arg(excel: &Excel, v: &Value) -> R<Json> {
    match v {
        Value::Object(Obj::Xl(XlObj::Range(r))) => Ok(json!({"range": excel.range_path(r)})),
        Value::Str(s) if !s.trim().is_empty() => Ok(json!({"text": s.to_string()})),
        _ => Err(VbaError::with(1004, "PivotCache SourceData requires a Range or address/table name")),
    }
}

fn encode_dest_arg(excel: &Excel, v: Option<&Value>) -> R<Json> {
    let Some(v) = v.filter(|v| !matches!(v, Value::Missing | Value::Empty | Value::Null)) else {
        return Ok(Json::Null);
    };
    match v {
        Value::Object(Obj::Xl(XlObj::Range(r))) => Ok(json!({"range": excel.range_path(r)})),
        Value::Str(s) => Ok(json!(s.to_string())),
        _ => Err(VbaError::with(1004, "TableDestination requires a Range or destination address")),
    }
}

fn string_list_arg(v: Option<&Value>) -> R<Option<Vec<String>>> {
    let Some(v) = v.filter(|v| !matches!(v, Value::Missing | Value::Empty | Value::Null)) else {
        return Ok(None);
    };
    match v {
        Value::Array(a) => {
            let a = a.borrow();
            let mut out = Vec::with_capacity(a.data.len());
            for item in &a.data {
                let s = item.to_str()?;
                if !s.is_empty() {
                    out.push(s);
                }
            }
            Ok(Some(out))
        }
        other => {
            let s = other.to_str()?;
            Ok(Some(if s.is_empty() { Vec::new() } else { vec![s] }))
        }
    }
}

impl Excel {
    fn pivot_wb_call(&mut self, host: &mut dyn Host, p: Json) -> R<Json> {
        self.flush(host)?;
        self.call_host(host, json!([{"p": "workbook"}]), "pivots", vec![p])
    }

    fn pivot_sheet_call(&mut self, host: &mut dyn Host, sheet: usize, p: Json) -> R<Json> {
        self.flush(host)?;
        self.call_host(host, self.sheet_path(sheet), "pivots", vec![p])
    }

    fn pivot_table_from_meta(&mut self, info: &Json) -> R<Value> {
        let id = u32_id(field(info, "id"))?;
        let sheet_name = field(info, "sheet").as_str().ok_or(VbaError::new(1004))?;
        let sheet = self.sheet_id(sheet_name);
        Ok(object(XlObj::Pivot(PivotRef { sheet, id, kind: PivotKindRef::Table, field: Rc::from(""), item: Rc::from("") })))
    }

    pub(super) fn pivot_caches(&mut self, host: &mut dyn Host, args: Args, named: &[(String, Value)]) -> R<Value> {
        if args.is_empty() && named.is_empty() { Ok(object(XlObj::PivotCaches)) } else { self.pivot_caches_member(host, "item", args, named) }
    }

    pub(super) fn pivot_caches_member(&mut self, host: &mut dyn Host, p: &str, args: Args, named: &[(String, Value)]) -> R<Value> {
        match p {
            "application" => {
                bind(args, named, &[], 0)?;
                Ok(object(XlObj::Application))
            }
            "parent" => {
                bind(args, named, &[], 0)?;
                Ok(object(XlObj::Workbook))
            }
            "create" | "add" => {
                let a = bind(args, named, &["SourceType", "SourceData", "Version"], 1)?;
                let src_type = a.first().ok_or(VbaError::new(449))?.to_i32()?;
                if src_type != 1 {
                    return Err(VbaError::with(1004, "Only worksheet database sources (xlDatabase) are supported for PivotCaches"));
                }
                let src_val = a.get(1).filter(|v| !matches!(v, Value::Missing)).ok_or(VbaError::new(449))?;
                let encoded = encode_source_arg(self, src_val)?;
                let out = self.pivot_wb_call(host, json!({"op": "validateSource", "source": encoded}))?;
                let source = field(&out, "source").as_str().ok_or(VbaError::new(1004))?;
                Ok(object(XlObj::PivotCache(PivotCacheRef::new(0, source))))
            }
            "count" | "item" => {
                let a = bind(args, named, if p == "item" { &["Index"] } else { &[] }, usize::from(p == "item"))?;
                let data = self.pivot_wb_call(host, json!({"op": "listCaches"}))?;
                let list = data.as_array().ok_or(VbaError::new(1004))?;
                if p == "count" {
                    return Ok(Value::Long(list.len() as i32));
                }
                let key = a.first().ok_or(VbaError::new(449))?;
                let idx = key.to_i64()?.checked_sub(1).and_then(|n| usize::try_from(n).ok()).ok_or(VbaError::new(9))?;
                let entry = list.get(idx).ok_or(VbaError::new(9))?;
                let id = u32_id(field(entry, "id"))?;
                let source = field(entry, "source").as_str().unwrap_or("");
                Ok(object(XlObj::PivotCache(PivotCacheRef::new(id, source))))
            }
            _ => Err(VbaError::new(438)),
        }
    }

    fn current_cache_source(&mut self, host: &mut dyn Host, cache: &PivotCacheRef) -> R<Rc<str>> {
        if cache.id() == 0 {
            return Ok(cache.source());
        }
        // A separately fetched PivotCache, PivotTable.SourceData or a sheet rename
        // can change the source without touching this particular reference.
        let reply = self.pivot_wb_call(host, json!({"op": "cacheSource", "id": cache.id()}))?;
        cache.accept_source(&reply)
    }

    pub(super) fn pivot_cache_member(&mut self, host: &mut dyn Host, cache: &PivotCacheRef, p: &str, args: Args, named: &[(String, Value)]) -> R<Value> {
        match p {
            "application" => {
                bind(args, named, &[], 0)?;
                Ok(object(XlObj::Application))
            }
            "parent" => {
                bind(args, named, &[], 0)?;
                Ok(object(XlObj::Workbook))
            }
            "sourcetype" => {
                bind(args, named, &[], 0)?;
                Ok(Value::Long(1))
            }
            "sourcedata" => {
                bind(args, named, &[], 0)?;
                Ok(Value::str(self.current_cache_source(host, cache)?.as_ref()))
            }
            "recordcount" => {
                bind(args, named, &[], 0)?;
                let source = self.current_cache_source(host, cache)?;
                let out = self.pivot_wb_call(host, json!({"op": "validateSource", "source": {"text": source.as_ref()}}))?;
                long(field(&out, "records"))
            }
            "refresh" => {
                bind(args, named, &[], 0)?;
                let source = self.current_cache_source(host, cache)?;
                self.pivot_wb_call(host, json!({"op": "refreshCache", "id": cache.id(), "source": source.as_ref()}))?;
                self.forget();
                Ok(Value::Empty)
            }
            "createpivottable" => {
                let a = bind(args, named, &["TableDestination", "TableName", "ReadData", "DefaultVersion"], 0)?;
                let dest = encode_dest_arg(self, a.first())?;
                let name = a.get(1).filter(|v| !matches!(v, Value::Missing)).map(Value::to_str).transpose()?;
                let source = self.current_cache_source(host, cache)?;
                let mut q = json!({"op": "createTable", "source": {"text": source.as_ref()}, "destination": dest});
                if let Some(n) = name {
                    put(&mut q, "name", json!(n))?;
                }
                let out = self.pivot_wb_call(host, q)?;
                self.forget();
                let table = self.pivot_table_from_meta(&out)?;
                if cache.id() == 0 {
                    cache.0.id.set(u32_id(field(&out, "id"))?);
                }
                Ok(table)
            }
            _ => Err(VbaError::new(438)),
        }
    }

    pub(super) fn assign_pivot_cache(&mut self, host: &mut dyn Host, cache: &PivotCacheRef, p: &str, args: Args, v: &Value) -> R<()> {
        if !args.is_empty() {
            return Err(VbaError::new(450));
        }
        if p != "sourcedata" {
            return Err(VbaError::new(438));
        }
        let encoded = encode_source_arg(self, v)?;
        let reply = self.pivot_wb_call(host, json!({"op": "changeCacheSource", "id": cache.id(), "source": encoded}))?;
        cache.accept_source(&reply)?;
        self.forget();
        Ok(())
    }

    pub(super) fn pivot_tables(&mut self, host: &mut dyn Host, sheet: usize, args: Args, named: &[(String, Value)]) -> R<Value> {
        if args.is_empty() && named.is_empty() { Ok(object(XlObj::PivotTables(sheet))) } else { self.pivot_tables_member(host, sheet, "item", args, named) }
    }

    pub(super) fn pivot_tables_member(&mut self, host: &mut dyn Host, sheet: usize, p: &str, args: Args, named: &[(String, Value)]) -> R<Value> {
        if matches!(p, "application" | "parent") {
            bind(args, named, &[], 0)?;
            return Ok(object(if p == "parent" { XlObj::Worksheet(sheet) } else { XlObj::Application }));
        }
        let a = bind(args, named, if p == "item" { &["Index"] } else { &[] }, usize::from(p == "item"))?;
        if !matches!(p, "item" | "count") {
            return Err(VbaError::new(438));
        }
        let data = self.pivot_sheet_call(host, sheet, json!({"op": "list"}))?;
        let list = data.as_array().ok_or(VbaError::new(1004))?;
        if p == "count" {
            return Ok(Value::Long(list.len() as i32));
        }
        let key = a.first().ok_or(VbaError::new(449))?;
        let entry = match key {
            Value::Str(n) => list.iter().find(|v| field(v, "name").as_str().is_some_and(|s| s.eq_ignore_ascii_case(n))),
            v => v.to_i64()?.checked_sub(1).and_then(|n| usize::try_from(n).ok()).and_then(|n| list.get(n)),
        }
        .ok_or(VbaError::new(9))?;
        let id = u32_id(field(entry, "id"))?;
        Ok(object(XlObj::Pivot(PivotRef { sheet, id, kind: PivotKindRef::Table, field: Rc::from(""), item: Rc::from("") })))
    }

    pub(super) fn range_pivot_table(&mut self, host: &mut dyn Host, r: XlRange, args: Args, named: &[(String, Value)]) -> R<Value> {
        bind(args, named, &[], 0)?;
        let out = self.pivot_sheet_call(host, r.sheet, json!({"op": "containing", "range": self.range_path(&r)}))?;
        if out.is_null() {
            return Err(VbaError::with(1004, "Unable to get the PivotTable property of the Range class"));
        }
        self.pivot_table_from_meta(&out)
    }

    pub(super) fn refresh_all_pivots(&mut self, host: &mut dyn Host, args: Args, named: &[(String, Value)]) -> R<Value> {
        bind(args, named, &[], 0)?;
        self.pivot_wb_call(host, json!({"op": "refreshAll"}))?;
        self.forget();
        Ok(Value::Empty)
    }

    pub(super) fn pivot_member(&mut self, host: &mut dyn Host, pt: &PivotRef, p: &str, args: Args, named: &[(String, Value)]) -> R<Value> {
        if p == "application" {
            bind(args, named, &[], 0)?;
            return Ok(object(XlObj::Application));
        }
        if p == "parent" {
            bind(args, named, &[], 0)?;
            return Ok(object(match pt.kind {
                PivotKindRef::Table => XlObj::Worksheet(pt.sheet),
                PivotKindRef::Items | PivotKindRef::Item => {
                    XlObj::Pivot(PivotRef { sheet: pt.sheet, id: pt.id, kind: PivotKindRef::Field, field: pt.field.clone(), item: Rc::from("") })
                }
                _ => XlObj::Pivot(PivotRef { sheet: pt.sheet, id: pt.id, kind: PivotKindRef::Table, field: Rc::from(""), item: Rc::from("") }),
            }));
        }

        match pt.kind {
            PivotKindRef::Table => self.pivot_table_member(host, pt, p, args, named),
            PivotKindRef::Fields
            | PivotKindRef::RowFields
            | PivotKindRef::ColumnFields
            | PivotKindRef::PageFields
            | PivotKindRef::DataFields
            | PivotKindRef::HiddenFields
            | PivotKindRef::VisibleFields => self.pivot_fields_member(host, pt, p, args, named),
            PivotKindRef::CalculatedFields => self.pivot_calc_fields_member(host, pt, p, args, named),
            PivotKindRef::Field | PivotKindRef::DataField => self.pivot_field_member(host, pt, p, args, named),
            PivotKindRef::Items => self.pivot_items_member(host, pt, p, args, named),
            PivotKindRef::Item => self.pivot_item_member(host, pt, p, args, named),
        }
    }

    fn pivot_table_member(&mut self, host: &mut dyn Host, pt: &PivotRef, p: &str, args: Args, named: &[(String, Value)]) -> R<Value> {
        match p {
            "refreshtable" => {
                bind(args, named, &[], 0)?;
                self.pivot_sheet_call(host, pt.sheet, json!({"op": "refresh", "id": pt.id}))?;
                self.forget();
                return Ok(Value::Bool(true));
            }
            "cleartable" => {
                bind(args, named, &[], 0)?;
                self.pivot_sheet_call(host, pt.sheet, json!({"op": "clear", "id": pt.id}))?;
                self.forget();
                return Ok(Value::Empty);
            }
            "rowaxislayout" => {
                let a = bind(args, named, &["RowLayout"], 1)?;
                let code = a.first().ok_or(VbaError::new(449))?.to_i32()?;
                self.pivot_sheet_call(host, pt.sheet, json!({"op": "setTable", "id": pt.id, "property": "rowAxisLayout", "value": code}))?;
                self.forget();
                return Ok(Value::Empty);
            }
            "adddatafield" => {
                let a = bind(args, named, &["Field", "Caption", "Function"], 1)?;
                let field_name = match a.first().ok_or(VbaError::new(449))? {
                    Value::Object(Obj::Xl(XlObj::Pivot(f))) if matches!(f.kind, PivotKindRef::Field | PivotKindRef::DataField) => f.field.to_string(),
                    other => other.to_str()?,
                };
                let caption = a.get(1).filter(|v| !matches!(v, Value::Missing)).map(Value::to_str).transpose()?;
                let func = a.get(2).filter(|v| !matches!(v, Value::Missing)).map(Value::to_i32).transpose()?;
                let mut q = json!({"op": "addDataField", "id": pt.id, "field": field_name});
                if let Some(c) = caption {
                    put(&mut q, "caption", json!(c))?;
                }
                if let Some(f) = func {
                    put(&mut q, "function", json!(f))?;
                }
                let out = self.pivot_sheet_call(host, pt.sheet, q)?;
                self.forget();
                let name = field(&out, "name").as_str().ok_or(VbaError::new(1004))?;
                return Ok(object(XlObj::Pivot(PivotRef {
                    sheet: pt.sheet,
                    id: pt.id,
                    kind: PivotKindRef::DataField,
                    field: Rc::from(name),
                    item: Rc::from(""),
                })));
            }
            "addfields" => {
                let a = bind(args, named, &["RowFields", "ColumnFields", "PageFields", "AddToTable"], 0)?;
                let rows = string_list_arg(a.first())?;
                let cols = string_list_arg(a.get(1))?;
                let pages = string_list_arg(a.get(2))?;
                let add_to = a.get(3).filter(|v| !matches!(v, Value::Missing)).map(Value::to_bool).transpose()?.unwrap_or(false);
                let mut q = json!({"op": "addFields", "id": pt.id, "addToTable": add_to});
                if let Some(r) = rows {
                    put(&mut q, "rows", json!(r))?;
                }
                if let Some(c) = cols {
                    put(&mut q, "columns", json!(c))?;
                }
                if let Some(pg) = pages {
                    put(&mut q, "pages", json!(pg))?;
                }
                self.pivot_sheet_call(host, pt.sheet, q)?;
                self.forget();
                return Ok(Value::Empty);
            }
            "getpivotdata" => {
                if !named.is_empty() {
                    return Err(VbaError::new(448));
                }
                let data_field = args.first().filter(|v| !matches!(v, Value::Missing)).map(Value::to_str).transpose()?;
                let rest = args.get(1..).unwrap_or(&[]);
                if !rest.len().is_multiple_of(2) {
                    return Err(VbaError::new(450));
                }
                let mut pairs = Vec::with_capacity(rest.len() / 2);
                for chunk in rest.as_chunks::<2>().0 {
                    let f = chunk.first().ok_or(VbaError::new(449))?.to_str()?;
                    let val = match chunk.get(1).ok_or(VbaError::new(449))? {
                        Value::Bool(b) => json!(b),
                        other => json!(other.to_str()?),
                    };
                    pairs.push(json!([f, val]));
                }
                let mut q = json!({"op": "getPivotData", "id": pt.id, "pairs": pairs});
                if let Some(df) = data_field {
                    put(&mut q, "dataField", json!(df))?;
                }
                let out = self.pivot_sheet_call(host, pt.sheet, q)?;
                return self.range_result(&out);
            }
            "pivotfields" | "rowfields" | "columnfields" | "pagefields" | "datafields" | "hiddenfields" | "visiblefields" => {
                let kind = match p {
                    "pivotfields" => PivotKindRef::Fields,
                    "rowfields" => PivotKindRef::RowFields,
                    "columnfields" => PivotKindRef::ColumnFields,
                    "pagefields" => PivotKindRef::PageFields,
                    "datafields" => PivotKindRef::DataFields,
                    "hiddenfields" => PivotKindRef::HiddenFields,
                    _ => PivotKindRef::VisibleFields,
                };
                let coll = PivotRef { sheet: pt.sheet, id: pt.id, kind, field: Rc::from(""), item: Rc::from("") };
                return if args.is_empty() && named.is_empty() {
                    Ok(object(XlObj::Pivot(coll)))
                } else {
                    self.pivot_fields_member(host, &coll, "item", args, named)
                };
            }
            "calculatedfields" => {
                bind(args, named, &[], 0)?;
                return Ok(object(XlObj::Pivot(PivotRef {
                    sheet: pt.sheet,
                    id: pt.id,
                    kind: PivotKindRef::CalculatedFields,
                    field: Rc::from(""),
                    item: Rc::from(""),
                })));
            }
            _ => {}
        }

        bind(args, named, &[], 0)?;
        let info = self.pivot_sheet_call(host, pt.sheet, json!({"op": "get", "id": pt.id}))?;
        match p {
            "name" | "value" => Ok(to_value(field(&info, "name"))),
            "sourcedata" => Ok(to_value(field(&info, "source"))),
            "pivotcache" => {
                let src = field(&info, "source").as_str().unwrap_or("");
                Ok(object(XlObj::PivotCache(PivotCacheRef::new(pt.id, src))))
            }
            "tablerange1" => {
                let v = field(&info, "tableRange1");
                if v.is_null() { Err(VbaError::new(1004)) } else { self.range_result(v) }
            }
            "tablerange2" => {
                let v = field(&info, "tableRange2");
                if v.is_null() { Err(VbaError::new(1004)) } else { self.range_result(v) }
            }
            "rowgrand" => Ok(to_value(field(&info, "rowGrand"))),
            "columngrand" => Ok(to_value(field(&info, "columnGrand"))),
            "enabledrilldown" => Ok(to_value(field(&info, "enableDrilldown"))),
            "tablestyle2" => Ok(to_value(field(&info, "tableStyle"))),
            "compactlayoutrowheader" => Ok(to_value(field(&info, "rowHeaderCaption"))),
            "compactlayoutcolumnheader" => Ok(to_value(field(&info, "colHeaderCaption"))),
            "nullstring" => Ok(to_value(field(&info, "nullString"))),
            _ => Err(VbaError::new(438)),
        }
    }

    fn pivot_field_entries(kind: PivotKindRef, info: &Json) -> R<Vec<(String, bool)>> {
        let mut out = Vec::new();
        match kind {
            PivotKindRef::Fields => {
                if let Some(arr) = field(info, "fields").as_array() {
                    for f in arr {
                        if let Some(n) = field(f, "name").as_str() {
                            out.push((n.to_owned(), false));
                        }
                    }
                }
            }
            PivotKindRef::RowFields => {
                if let Some(arr) = field(info, "rowFields").as_array() {
                    for n in arr.iter().filter_map(Json::as_str) {
                        out.push((n.to_owned(), false));
                    }
                }
            }
            PivotKindRef::ColumnFields => {
                if let Some(arr) = field(info, "columnFields").as_array() {
                    for n in arr.iter().filter_map(Json::as_str) {
                        out.push((n.to_owned(), false));
                    }
                }
            }
            PivotKindRef::PageFields => {
                if let Some(arr) = field(info, "pageFields").as_array() {
                    for n in arr.iter().filter_map(Json::as_str) {
                        out.push((n.to_owned(), false));
                    }
                }
            }
            PivotKindRef::DataFields => {
                if let Some(arr) = field(info, "dataFields").as_array() {
                    for f in arr {
                        if let Some(n) = field(f, "name").as_str() {
                            out.push((n.to_owned(), true));
                        }
                    }
                }
            }
            PivotKindRef::HiddenFields => {
                if let Some(arr) = field(info, "fields").as_array() {
                    for f in arr {
                        if field(f, "orientation").as_i64() == Some(0)
                            && let Some(n) = field(f, "name").as_str()
                        {
                            out.push((n.to_owned(), false));
                        }
                    }
                }
            }
            PivotKindRef::VisibleFields => {
                if let Some(arr) = field(info, "fields").as_array() {
                    for f in arr {
                        if field(f, "orientation").as_i64().is_some_and(|o| o != 0)
                            && let Some(n) = field(f, "name").as_str()
                        {
                            out.push((n.to_owned(), false));
                        }
                    }
                }
            }
            _ => return Err(VbaError::new(438)),
        }
        Ok(out)
    }

    fn pivot_fields_member(&mut self, host: &mut dyn Host, pt: &PivotRef, p: &str, args: Args, named: &[(String, Value)]) -> R<Value> {
        let a = bind(args, named, if p == "item" { &["Index"] } else { &[] }, usize::from(p == "item"))?;
        if !matches!(p, "count" | "item") {
            return Err(VbaError::new(438));
        }
        let info = self.pivot_sheet_call(host, pt.sheet, json!({"op": "get", "id": pt.id}))?;
        let entries = Self::pivot_field_entries(pt.kind, &info)?;
        if p == "count" {
            return Ok(Value::Long(entries.len() as i32));
        }
        let key = a.first().ok_or(VbaError::new(449))?;
        let found = match key {
            Value::Str(n) => entries.iter().find(|(name, _)| name.eq_ignore_ascii_case(n)).cloned().or_else(|| {
                // In `PivotFields("Sum of Sales")`, also allow resolving DataFields by caption.
                if pt.kind == PivotKindRef::Fields {
                    field(&info, "dataFields")
                        .as_array()
                        .and_then(|arr| arr.iter().find(|d| field(d, "name").as_str().is_some_and(|s| s.eq_ignore_ascii_case(n))))
                        .and_then(|d| field(d, "name").as_str().map(|s| (s.to_owned(), true)))
                } else {
                    None
                }
            }),
            v => v.to_i64()?.checked_sub(1).and_then(|n| usize::try_from(n).ok()).and_then(|n| entries.get(n).cloned()),
        }
        .ok_or(VbaError::new(9))?;
        Ok(object(XlObj::Pivot(PivotRef {
            sheet: pt.sheet,
            id: pt.id,
            kind: if found.1 { PivotKindRef::DataField } else { PivotKindRef::Field },
            field: Rc::from(found.0),
            item: Rc::from(""),
        })))
    }

    fn pivot_calc_fields_member(&mut self, host: &mut dyn Host, pt: &PivotRef, p: &str, args: Args, named: &[(String, Value)]) -> R<Value> {
        if p == "add" {
            let a = bind(args, named, &["Name", "Formula", "UseStandardFormula"], 2)?;
            let name = a.first().ok_or(VbaError::new(449))?.to_str()?;
            let formula = a.get(1).ok_or(VbaError::new(449))?.to_str()?;
            self.pivot_sheet_call(host, pt.sheet, json!({"op": "addCalcField", "id": pt.id, "name": name, "formula": formula}))?;
            self.forget();
            return Ok(object(XlObj::Pivot(PivotRef { sheet: pt.sheet, id: pt.id, kind: PivotKindRef::Field, field: Rc::from(name), item: Rc::from("") })));
        }
        let a = bind(args, named, if p == "item" { &["Index"] } else { &[] }, usize::from(p == "item"))?;
        if !matches!(p, "count" | "item") {
            return Err(VbaError::new(438));
        }
        let info = self.pivot_sheet_call(host, pt.sheet, json!({"op": "get", "id": pt.id}))?;
        let list = field(&info, "calculatedFields").as_array().ok_or(VbaError::new(1004))?;
        if p == "count" {
            return Ok(Value::Long(list.len() as i32));
        }
        let key = a.first().ok_or(VbaError::new(449))?;
        let entry = match key {
            Value::Str(n) => list.iter().find(|c| field(c, "name").as_str().is_some_and(|s| s.eq_ignore_ascii_case(n))),
            v => v.to_i64()?.checked_sub(1).and_then(|n| usize::try_from(n).ok()).and_then(|n| list.get(n)),
        }
        .ok_or(VbaError::new(9))?;
        let name = field(entry, "name").as_str().ok_or(VbaError::new(1004))?;
        Ok(object(XlObj::Pivot(PivotRef { sheet: pt.sheet, id: pt.id, kind: PivotKindRef::Field, field: Rc::from(name), item: Rc::from("") })))
    }

    fn pivot_field_member(&mut self, host: &mut dyn Host, pt: &PivotRef, p: &str, args: Args, named: &[(String, Value)]) -> R<Value> {
        let is_data = pt.kind == PivotKindRef::DataField;
        match p {
            "pivotitems" => {
                if is_data {
                    return Err(VbaError::with(1004, "PivotItems is not available on a DataField"));
                }
                let coll = PivotRef { sheet: pt.sheet, id: pt.id, kind: PivotKindRef::Items, field: pt.field.clone(), item: Rc::from("") };
                return if args.is_empty() && named.is_empty() {
                    Ok(object(XlObj::Pivot(coll)))
                } else {
                    self.pivot_items_member(host, &coll, "item", args, named)
                };
            }
            "clearallfilters" => {
                bind(args, named, &[], 0)?;
                self.pivot_sheet_call(
                    host,
                    pt.sheet,
                    json!({"op": "setField", "id": pt.id, "field": pt.field.as_ref(), "isData": is_data, "property": "clearFilters", "value": true}),
                )?;
                self.forget();
                return Ok(Value::Empty);
            }
            "autosort" => {
                let a = bind(args, named, &["Order", "Field"], 2)?;
                let order = a.first().ok_or(VbaError::new(449))?.to_i32()?;
                let by = a.get(1).ok_or(VbaError::new(449))?.to_str()?;
                self.pivot_sheet_call(
                    host,
                    pt.sheet,
                    json!({"op": "setField", "id": pt.id, "field": pt.field.as_ref(), "isData": is_data, "property": "autoSort", "value": {"order": order, "by": by}}),
                )?;
                self.forget();
                return Ok(Value::Empty);
            }
            "subtotals" => {
                let a = bind(args, named, &["Index"], 1)?;
                let idx = a.first().ok_or(VbaError::new(449))?.to_i32()?;
                if !(1..=12).contains(&idx) {
                    return Err(VbaError::new(9));
                }
                let info = self.pivot_sheet_call(host, pt.sheet, json!({"op": "get", "id": pt.id}))?;
                let f = field(&info, "fields")
                    .as_array()
                    .and_then(|arr| arr.iter().find(|x| field(x, "name").as_str().is_some_and(|s| s.eq_ignore_ascii_case(&pt.field))))
                    .ok_or(VbaError::new(1004))?;
                return Ok(Value::Bool(idx == 1 && field(f, "subtotal") == &json!(true)));
            }
            _ => {}
        }

        bind(args, named, &[], 0)?;
        let info = self.pivot_sheet_call(host, pt.sheet, json!({"op": "get", "id": pt.id}))?;
        if is_data {
            let df = field(&info, "dataFields")
                .as_array()
                .and_then(|arr| arr.iter().find(|x| field(x, "name").as_str().is_some_and(|s| s.eq_ignore_ascii_case(&pt.field))))
                .ok_or(VbaError::new(1004))?;
            return match p {
                "name" | "value" => Ok(to_value(field(df, "name"))),
                "sourcename" => Ok(to_value(field(df, "sourceName"))),
                "caption" => Ok(to_value(field(df, "caption"))),
                "orientation" => long(field(df, "orientation")),
                "position" => long(field(df, "position")),
                "function" => long(field(df, "function")),
                "calculation" => long(field(df, "calculation")),
                "numberformat" => Ok(to_value(field(df, "numberFormat"))),
                _ => Err(VbaError::new(438)),
            };
        }

        let f = field(&info, "fields")
            .as_array()
            .and_then(|arr| arr.iter().find(|x| field(x, "name").as_str().is_some_and(|s| s.eq_ignore_ascii_case(&pt.field))))
            .ok_or(VbaError::new(1004))?;
        match p {
            "name" | "value" => Ok(to_value(field(f, "name"))),
            "sourcename" => Ok(to_value(field(f, "sourceName"))),
            "caption" => Ok(to_value(field(f, "caption"))),
            "orientation" => long(field(f, "orientation")),
            "position" => long(field(f, "position")),
            "currentpage" => Ok(to_value(field(f, "currentPage"))),
            "autosortorder" => long(field(f, "sortOrder")),
            "autosortfield" => Ok(to_value(field(f, "sortField"))),
            "repeatlabels" => long(field(f, "repeatLabels")),
            "numberformat" => Ok(to_value(field(f, "numberFormat"))),
            "formula" => Ok(to_value(field(f, "formula"))),
            "function" | "calculation" => {
                let df = field(&info, "dataFields")
                    .as_array()
                    .and_then(|arr| arr.iter().find(|x| field(x, "sourceName").as_str().is_some_and(|s| s.eq_ignore_ascii_case(&pt.field))))
                    .ok_or(VbaError::new(1004))?;
                long(field(df, p))
            }
            _ => Err(VbaError::new(438)),
        }
    }

    fn pivot_items_member(&mut self, host: &mut dyn Host, pt: &PivotRef, p: &str, args: Args, named: &[(String, Value)]) -> R<Value> {
        let a = bind(args, named, if p == "item" { &["Index"] } else { &[] }, usize::from(p == "item"))?;
        if !matches!(p, "count" | "item") {
            return Err(VbaError::new(438));
        }
        let data = self.pivot_sheet_call(host, pt.sheet, json!({"op": "listItems", "id": pt.id, "field": pt.field.as_ref()}))?;
        let list = data.as_array().ok_or(VbaError::new(1004))?;
        if p == "count" {
            return Ok(Value::Long(list.len() as i32));
        }
        let key = a.first().ok_or(VbaError::new(449))?;
        let entry = match key {
            Value::Str(n) => list.iter().find(|x| field(x, "name").as_str().is_some_and(|s| s.eq_ignore_ascii_case(n))),
            v => v.to_i64()?.checked_sub(1).and_then(|n| usize::try_from(n).ok()).and_then(|n| list.get(n)),
        }
        .ok_or(VbaError::new(9))?;
        let name = field(entry, "name").as_str().ok_or(VbaError::new(1004))?;
        Ok(object(XlObj::Pivot(PivotRef { sheet: pt.sheet, id: pt.id, kind: PivotKindRef::Item, field: pt.field.clone(), item: Rc::from(name) })))
    }

    fn pivot_item_member(&mut self, host: &mut dyn Host, pt: &PivotRef, p: &str, args: Args, named: &[(String, Value)]) -> R<Value> {
        bind(args, named, &[], 0)?;
        let data = self.pivot_sheet_call(host, pt.sheet, json!({"op": "listItems", "id": pt.id, "field": pt.field.as_ref()}))?;
        let list = data.as_array().ok_or(VbaError::new(1004))?;
        let item = list.iter().find(|x| field(x, "name").as_str().is_some_and(|s| s.eq_ignore_ascii_case(&pt.item))).ok_or(VbaError::new(1004))?;
        match p {
            "name" | "value" | "sourcename" => Ok(to_value(field(item, "name"))),
            "caption" => Ok(to_value(field(item, "caption"))),
            "visible" => Ok(to_value(field(item, "visible"))),
            "showdetail" => Ok(to_value(field(item, "showDetail"))),
            "position" => long(field(item, "position")),
            _ => Err(VbaError::new(438)),
        }
    }

    pub(super) fn assign_pivot(&mut self, host: &mut dyn Host, pt: &PivotRef, p: &str, args: Args, v: &Value) -> R<()> {
        match pt.kind {
            PivotKindRef::Table => {
                if !args.is_empty() {
                    return Err(VbaError::new(450));
                }
                let (prop, val) = match p {
                    "name" => ("name", json!(v.to_str()?)),
                    "rowgrand" => ("rowGrand", json!(v.to_bool()?)),
                    "columngrand" => ("columnGrand", json!(v.to_bool()?)),
                    "enabledrilldown" => ("enableDrilldown", json!(v.to_bool()?)),
                    "tablestyle2" => ("tableStyle", json!(v.to_str()?)),
                    "compactlayoutrowheader" => ("rowHeaderCaption", json!(v.to_str()?)),
                    "compactlayoutcolumnheader" => ("colHeaderCaption", json!(v.to_str()?)),
                    "nullstring" => ("nullString", json!(v.to_str()?)),
                    "sourcedata" => ("sourceData", encode_source_arg(self, v)?),
                    _ => return Err(VbaError::new(438)),
                };
                self.pivot_sheet_call(host, pt.sheet, json!({"op": "setTable", "id": pt.id, "property": prop, "value": val}))?;
                self.forget();
                Ok(())
            }
            PivotKindRef::Field | PivotKindRef::DataField => {
                let is_data = pt.kind == PivotKindRef::DataField;
                if p == "subtotals" {
                    if args.len() != 1 {
                        return Err(VbaError::new(450));
                    }
                    let idx = args.first().ok_or(VbaError::new(449))?.to_i32()?;
                    if idx != 1 {
                        return Err(VbaError::with(1004, "Only automatic subtotals (Subtotals(1)) are supported"));
                    }
                    self.pivot_sheet_call(
                        host,
                        pt.sheet,
                        json!({"op": "setField", "id": pt.id, "field": pt.field.as_ref(), "isData": is_data, "property": "subtotal", "value": v.to_bool()?}),
                    )?;
                    self.forget();
                    return Ok(());
                }
                if !args.is_empty() {
                    return Err(VbaError::new(450));
                }
                let (prop, val) = match p {
                    "orientation" => ("orientation", json!(v.to_i32()?)),
                    "position" => ("position", json!(v.to_i32()?)),
                    "caption" | "name" => ("caption", json!(v.to_str()?)),
                    "function" => ("function", json!(v.to_i32()?)),
                    "calculation" => ("calculation", json!(v.to_i32()?)),
                    "numberformat" => ("numberFormat", json!(v.to_str()?)),
                    "currentpage" => ("currentPage", json!(v.to_str()?)),
                    "repeatlabels" => ("repeatLabels", json!(v.to_i32()?)),
                    _ => return Err(VbaError::new(438)),
                };
                self.pivot_sheet_call(
                    host,
                    pt.sheet,
                    json!({"op": "setField", "id": pt.id, "field": pt.field.as_ref(), "isData": is_data, "property": prop, "value": val}),
                )?;
                self.forget();
                Ok(())
            }
            PivotKindRef::Item => {
                if !args.is_empty() {
                    return Err(VbaError::new(450));
                }
                let (prop, val) = match p {
                    "visible" => ("visible", json!(v.to_bool()?)),
                    "showdetail" => ("showDetail", json!(v.to_bool()?)),
                    "caption" => ("caption", json!(v.to_str()?)),
                    _ => return Err(VbaError::new(438)),
                };
                self.pivot_sheet_call(
                    host,
                    pt.sheet,
                    json!({"op": "setItem", "id": pt.id, "field": pt.field.as_ref(), "item": pt.item.as_ref(), "property": prop, "value": val}),
                )?;
                self.forget();
                Ok(())
            }
            _ => Err(VbaError::new(438)),
        }
    }

    pub(super) fn pivot_items_for_each(&mut self, host: &mut dyn Host, o: &XlObj) -> R<Vec<Value>> {
        match o {
            XlObj::PivotCaches => {
                let data = self.pivot_wb_call(host, json!({"op": "listCaches"}))?;
                let list = data.as_array().ok_or(VbaError::new(1004))?;
                list.iter()
                    .map(|entry| {
                        let id = u32_id(field(entry, "id"))?;
                        let src = field(entry, "source").as_str().unwrap_or("");
                        Ok(object(XlObj::PivotCache(PivotCacheRef::new(id, src))))
                    })
                    .collect()
            }
            XlObj::PivotTables(sheet) => {
                let data = self.pivot_sheet_call(host, *sheet, json!({"op": "list"}))?;
                let list = data.as_array().ok_or(VbaError::new(1004))?;
                list.iter()
                    .map(|entry| {
                        let id = u32_id(field(entry, "id"))?;
                        Ok(object(XlObj::Pivot(PivotRef { sheet: *sheet, id, kind: PivotKindRef::Table, field: Rc::from(""), item: Rc::from("") })))
                    })
                    .collect()
            }
            XlObj::Pivot(pt) => match pt.kind {
                PivotKindRef::Fields
                | PivotKindRef::RowFields
                | PivotKindRef::ColumnFields
                | PivotKindRef::PageFields
                | PivotKindRef::DataFields
                | PivotKindRef::HiddenFields
                | PivotKindRef::VisibleFields => {
                    let info = self.pivot_sheet_call(host, pt.sheet, json!({"op": "get", "id": pt.id}))?;
                    let entries = Self::pivot_field_entries(pt.kind, &info)?;
                    Ok(entries
                        .into_iter()
                        .map(|(name, is_data)| {
                            object(XlObj::Pivot(PivotRef {
                                sheet: pt.sheet,
                                id: pt.id,
                                kind: if is_data { PivotKindRef::DataField } else { PivotKindRef::Field },
                                field: Rc::from(name),
                                item: Rc::from(""),
                            }))
                        })
                        .collect())
                }
                PivotKindRef::CalculatedFields => {
                    let info = self.pivot_sheet_call(host, pt.sheet, json!({"op": "get", "id": pt.id}))?;
                    let list = field(&info, "calculatedFields").as_array().ok_or(VbaError::new(1004))?;
                    Ok(list
                        .iter()
                        .filter_map(|c| field(c, "name").as_str())
                        .map(|n| {
                            object(XlObj::Pivot(PivotRef { sheet: pt.sheet, id: pt.id, kind: PivotKindRef::Field, field: Rc::from(n), item: Rc::from("") }))
                        })
                        .collect())
                }
                PivotKindRef::Items => {
                    let data = self.pivot_sheet_call(host, pt.sheet, json!({"op": "listItems", "id": pt.id, "field": pt.field.as_ref()}))?;
                    let list = data.as_array().ok_or(VbaError::new(1004))?;
                    Ok(list
                        .iter()
                        .filter_map(|x| field(x, "name").as_str())
                        .map(|n| {
                            object(XlObj::Pivot(PivotRef { sheet: pt.sheet, id: pt.id, kind: PivotKindRef::Item, field: pt.field.clone(), item: Rc::from(n) }))
                        })
                        .collect())
                }
                _ => Err(VbaError::new(438)),
            },
            _ => Err(VbaError::new(438)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fakehost::Book;
    use crate::vba::builtins::constant;

    #[test]
    fn pivot_constants_and_kind_tags_roundtrip() {
        for (name, want) in [
            ("xlDatabase", 1),
            ("xlExternal", 2),
            ("xlHidden", 0),
            ("xlRowField", 1),
            ("xlColumnField", 2),
            ("xlPageField", 3),
            ("xlDataField", 4),
            ("xlSum", -4157),
            ("xlCount", -4112),
            ("xlAverage", -4106),
            ("xlMax", -4136),
            ("xlMin", -4139),
            ("xlCompactRow", 0),
            ("xlTabularRow", 1),
            ("xlOutlineRow", 2),
            ("xlPercentOfTotal", 8),
            ("xlNoAdditionalCalculation", -4143),
            ("xlManual", -4135),
            ("xlRepeatLabels", 2),
            ("xlDoNotRepeatLabels", 1),
        ] {
            assert_eq!(constant(name), Some(Value::Long(want)), "{name}");
        }
        for kind in [
            PivotKindRef::Table,
            PivotKindRef::Fields,
            PivotKindRef::RowFields,
            PivotKindRef::ColumnFields,
            PivotKindRef::PageFields,
            PivotKindRef::DataFields,
            PivotKindRef::HiddenFields,
            PivotKindRef::VisibleFields,
            PivotKindRef::CalculatedFields,
            PivotKindRef::Field,
            PivotKindRef::DataField,
            PivotKindRef::Items,
            PivotKindRef::Item,
        ] {
            assert_eq!(PivotKindRef::parse(kind.tag()), Some(kind));
            assert!(!kind.type_name().is_empty());
        }
    }

    #[test]
    fn pivot_validation_rejects_unsupported_source_types_and_datafield_items_without_host_calls() {
        let mut xl = Excel::default();
        let mut host = crate::tests::FakeHost(Book::default());
        let err = xl.member(&mut host, &XlObj::PivotCaches, "Create", &[Value::Long(2), Value::str("A1:B3")], &[]).unwrap_err();
        assert_eq!(err.number, 1004);
        let df = XlObj::Pivot(PivotRef { sheet: 0, id: 1, kind: PivotKindRef::DataField, field: Rc::from("Sum of Sales"), item: Rc::from("") });
        let err = xl.member(&mut host, &df, "PivotItems", &[], &[]).unwrap_err();
        assert_eq!(err.number, 1004);
        let pf = XlObj::Pivot(PivotRef { sheet: 0, id: 1, kind: PivotKindRef::Field, field: Rc::from("Region"), item: Rc::from("") });
        let err = xl.assign(&mut host, &pf, "Subtotals", &[Value::Long(2)], &Value::Bool(true)).unwrap_err();
        assert_eq!(err.number, 1004);
    }
}
