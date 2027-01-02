//! Bounded, typed run-time checkpoints. No AST, cache, file path or executable is restored.
use super::{Interp, Slot, Ty, Var};
use crate::excel::{XlObj, XlRange};
use crate::model::Model;
use crate::vba::value::{Array, Obj, Value};
use serde_json::{Value as Json, json};
use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::rc::Rc;

const LIMIT: usize = 4 << 20;
const VALUES: usize = 50_000;
fn read_v15_byte(value: Value) -> Result<Value, String> {
    match value {
        Value::Int(n) => u8::try_from(n).map(Value::Byte).map_err(|_| bad()),
        _ => Err(bad()),
    }
}

fn bad() -> String {
    "Invalid or unsupported VBA runtime checkpoint".into()
}
fn ty(t: Ty) -> &'static str {
    match t {
        Ty::Variant => "variant",
        Ty::Byte => "byte",
        Ty::Integer => "integer",
        Ty::Long => "long",
        Ty::LongLong => "longlong",
        Ty::Single => "single",
        Ty::Double => "double",
        Ty::Currency => "currency",
        Ty::String => "string",
        Ty::Boolean => "boolean",
        Ty::Date => "date",
        Ty::Object => "object",
        Ty::Record => "record",
    }
}
fn read_ty(s: &Json) -> Result<Ty, String> {
    Ok(match s.as_str() {
        Some("variant") => Ty::Variant,
        Some("byte") => Ty::Byte,
        Some("integer") => Ty::Integer,
        Some("long") => Ty::Long,
        Some("longlong") if usize::BITS == 64 => Ty::LongLong,
        Some("single") => Ty::Single,
        Some("double") => Ty::Double,
        Some("currency") => Ty::Currency,
        Some("string") => Ty::String,
        Some("boolean") => Ty::Boolean,
        Some("date") => Ty::Date,
        Some("object") => Ty::Object,
        Some("record") => Ty::Record,
        _ => return Err(bad()),
    })
}

#[derive(Default)]
struct Encoder {
    owner_uid: Option<u64>,
    native_scope: Option<u64>,
    relocations: BTreeMap<(u64, usize), (u64, usize)>,
    book_sheets: BTreeMap<u64, Vec<String>>,
    used_books: std::collections::BTreeSet<u64>,
    nodes: Vec<Json>,
    seen: HashMap<(u8, usize), usize>,
    active: HashSet<(u8, usize)>,
    count: usize,
    bytes: usize,
}
impl Encoder {
    fn charge(&mut self, bytes: usize) -> Result<(), String> {
        self.bytes = self.bytes.saturating_add(bytes);
        if self.bytes > LIMIT {
            return Err("VBA runtime checkpoint exceeds 4 MiB".into());
        }
        Ok(())
    }
    fn names(&mut self, names: &[&str]) -> Result<(), String> {
        for name in names {
            if name.len() > 256 {
                return Err("VBA runtime identifier exceeds 256 bytes".into());
            }
            self.charge(name.len() + 32)?;
        }
        Ok(())
    }
    fn value(&mut self, v: &Value, depth: usize) -> Result<Json, String> {
        self.count += 1;
        self.charge(48)?;
        if depth > 64 || self.count > VALUES {
            return Err("VBA runtime checkpoint exceeds its value/depth limit".into());
        }
        Ok(match v {
            Value::Empty => json!(["empty"]),
            Value::Null => json!(["null"]),
            Value::Error(code) => json!(["error", code]),
            Value::Nothing => json!(["nothing"]),
            Value::Missing => json!(["missing"]),
            Value::Bool(v) => json!(["bool", v]),
            Value::Byte(v) => json!(["byte", v]),
            Value::Int(v) => json!(["int", v]),
            Value::Long(v) => json!(["long", v]),
            Value::LongLong(v) => json!(["longlong", v.to_string()]),
            Value::Decimal(v) => json!(["decimal", v.mantissa().to_string(), v.scale()]),
            Value::Currency(v) => json!(["currency", v.units().to_string()]),
            Value::Single(v) if v.is_finite() => json!(["single", format!("{:08x}", v.to_bits())]),
            Value::Double(v) if v.is_finite() => json!(["number", v]),
            Value::Date(v) if v.is_finite() => json!(["date", v]),
            Value::Str(s) => {
                self.charge(s.len().saturating_add(s.packed_bytes().map_or(0, <[u8]>::len)))?;
                if let Some(raw) = s.packed_bytes() { json!(["bstr", crate::base64::encode(raw)]) } else { json!(["str", s.as_ref()]) }
            }
            Value::Array(a) => {
                let key = (0, Rc::as_ptr(a) as usize);
                if self.active.contains(&key) {
                    return Err("Cyclic VBA arrays/collections cannot be checkpointed".into());
                }
                if let Some(id) = self.seen.get(&key) {
                    return Ok(json!(["ref", id]));
                }
                self.active.insert(key);
                let a = a.try_borrow().map_err(|_| bad())?;
                let data = a.data.iter().map(|v| self.value(v, depth + 1)).collect::<Result<Vec<_>, _>>()?;
                let id = self.nodes.len();
                self.nodes.push(json!(["array", a.bounds, data, a.element]));
                self.seen.insert(key, id);
                self.active.remove(&key);
                json!(["ref", id])
            }
            Value::Object(Obj::Collection(c)) => {
                let key = (1, Rc::as_ptr(c) as usize);
                if self.active.contains(&key) {
                    return Err("Cyclic VBA arrays/collections cannot be checkpointed".into());
                }
                if let Some(id) = self.seen.get(&key) {
                    return Ok(json!(["ref", id]));
                }
                self.active.insert(key);
                let data = c
                    .try_borrow()
                    .map_err(|_| bad())?
                    .iter()
                    .map(|(k, v)| {
                        self.charge(k.as_ref().map_or(0, String::len))?;
                        Ok(json!([k, self.value(v, depth + 1)?]))
                    })
                    .collect::<Result<Vec<_>, String>>()?;
                let id = self.nodes.len();
                self.nodes.push(json!(["collection", data]));
                self.seen.insert(key, id);
                self.active.remove(&key);
                json!(["ref", id])
            }
            Value::Object(Obj::Dictionary(d)) => {
                let key = (2, Rc::as_ptr(d) as usize);
                if self.active.contains(&key) {
                    return Err("Cyclic dictionaries cannot be checkpointed".into());
                }
                if let Some(id) = self.seen.get(&key) {
                    return Ok(json!(["ref", id]));
                }
                self.active.insert(key);
                let d = d.try_borrow().map_err(|_| bad())?;
                let data =
                    d.entries.iter().map(|(k, v)| Ok(json!([self.value(k, depth + 1)?, self.value(v, depth + 1)?]))).collect::<Result<Vec<_>, String>>()?;
                let id = self.nodes.len();
                self.nodes.push(json!(["dictionary", d.mode, data]));
                self.seen.insert(key, id);
                self.active.remove(&key);
                json!(["ref", id])
            }
            Value::Record(r) => {
                let key = (3, Rc::as_ptr(r) as usize);
                if self.active.contains(&key) {
                    return Err(bad());
                }
                if let Some(id) = self.seen.get(&key) {
                    return Ok(json!(["ref", id]));
                }
                self.names(&[&r.name])?;
                self.active.insert(key);
                let mut fields = Vec::new();
                for (name, slot) in sorted(&r.fields) {
                    self.names(&[name])?;
                    fields.push(json!([name, self.slot_depth(slot, depth + 1)?]));
                }
                let id = self.nodes.len();
                self.nodes.push(json!(["record", r.module, r.name.as_ref(), fields]));
                self.active.remove(&key);
                self.seen.insert(key, id);
                json!(["ref", id])
            }
            Value::Object(Obj::Class(c)) => {
                self.names(&[&c.name])?;
                json!(["class", c.id, c.name.as_ref(), c.interface.as_deref()])
            }
            Value::Object(Obj::Ado(o)) => json!(["ado", o.id, o.kind, o.index]),
            Value::Object(Obj::Com(o)) => json!(["com", o.id]),
            Value::Object(Obj::Form(o)) => {
                self.names(&[&o.name, o.control.as_deref().unwrap_or("")])?;
                json!(["form", o.name.as_ref(), o.control.as_deref(), o.collection.as_deref()])
            }
            Value::Object(Obj::Err) => json!(["err"]),
            Value::Object(Obj::Debug) => json!(["debug"]),
            Value::Object(Obj::Xl(o)) if o.relocate(self.owner_uid, self.native_scope, &self.relocations) != *o => {
                self.value(&Value::Object(Obj::Xl(o.relocate(self.owner_uid, self.native_scope, &self.relocations))), depth + 1)?
            }
            Value::Object(Obj::Xl(o)) => match o {
                XlObj::FormatCondition(c) => {
                    json!(["formatCondition", self.value(&Value::Object(Obj::Xl(XlObj::Range(c.range))), depth + 1)?, c.uid.to_string(), c.part.tag()])
                }
                XlObj::Feature(r, k) => json!(["cellFeature", self.value(&Value::Object(Obj::Xl(XlObj::Range(*r))), depth + 1)?, k.name()]),
                XlObj::Borders(r, index) => json!(["borders", self.value(&Value::Object(Obj::Xl(XlObj::Range(*r))), depth + 1)?, index]),
                XlObj::Application => json!(["application"]),
                XlObj::Workbook => json!(["workbook"]),
                XlObj::Workbooks => json!(["workbooks"]),
                XlObj::InWorkbook(id, inner) => {
                    if *id == 0 || matches!(inner.as_ref(), XlObj::InWorkbook(..) | XlObj::Application | XlObj::Workbooks) {
                        return Err(bad());
                    }
                    self.book_sheets.entry(*id).or_default();
                    self.used_books.insert(*id);
                    let old = self.native_scope;
                    self.native_scope = Some(*id);
                    let v = self.value(&Value::Object(Obj::Xl((**inner).clone())), depth + 1);
                    self.native_scope = old;
                    json!(["inworkbook", id.to_string(), v?])
                }
                XlObj::Worksheets => json!(["worksheets"]),
                XlObj::PageSetup(i) => json!(["pagesetup", i]),
                XlObj::Worksheet(i) => json!(["worksheet", i]),
                XlObj::WorksheetFunction => json!(["worksheetfunction"]),
                XlObj::Shapes(sheet) => json!(["shapes", sheet]),
                XlObj::Shape(c) => json!(["shape", c.sheet, c.uid.to_string(), c.part.tag()]),
                XlObj::ChartObjects(sheet) => json!(["chartobjects", sheet]),
                XlObj::Chart(c) => json!(["chart", c.sheet, c.uid.to_string(), c.kind.tag(), c.series.to_string()]),
                XlObj::PivotCaches => json!(["pivotcaches"]),
                XlObj::PivotCache(c) => {
                    let source = c.source();
                    if source.len() > 65_536 {
                        return Err("PivotCache source exceeds 64 KiB".into());
                    }
                    self.charge(source.len() + 32)?;
                    json!(["pivotcache", c.id(), source.as_ref()])
                }
                XlObj::PivotTables(sheet) => json!(["pivottables", sheet]),
                XlObj::Pivot(p) => {
                    if p.field.len() > 255 || p.item.len() > 65_536 {
                        return Err("PivotTable reference text exceeds limits".into());
                    }
                    self.charge(p.field.len() + p.item.len() + 48)?;
                    json!(["pivot", p.sheet, p.id, p.kind.tag(), p.field.as_ref(), p.item.as_ref()])
                }
                XlObj::ListObjects(sheet) => json!(["listobjects", sheet]),
                XlObj::Table(t) => json!(["table", t.sheet, t.uid.to_string(), t.kind.tag(), t.index, t.shape.to_string()]),
                XlObj::Names(sheet) => json!(["names", sheet]),
                XlObj::DefinedName { sheet, name } => {
                    if name.chars().count() > 255 {
                        return Err("Defined name exceeds 255 characters".into());
                    }
                    self.charge(name.len() + 32)?;
                    json!(["definedname", sheet, name.as_ref()])
                }
                XlObj::AutoFilter(sheet) => json!(["autofilter", sheet]),
                XlObj::Filters(sheet) => json!(["filters", sheet]),
                XlObj::Filter(sheet, index) => json!(["filter", sheet, index]),

                XlObj::MultiRange(ranges) | XlObj::Areas(ranges) | XlObj::MultiFont(ranges) | XlObj::MultiInterior(ranges) => {
                    if ranges.len() > 65_536 {
                        return Err("Too many stored range areas".into());
                    }
                    let mut out = Vec::new();
                    for r in ranges.iter() {
                        out.push(self.value(&Value::Object(Obj::Xl(XlObj::Range(*r))), depth + 1)?);
                    }
                    json!([
                        match o {
                            XlObj::Areas(_) => "areas",
                            XlObj::MultiFont(_) => "multifont",
                            XlObj::MultiInterior(_) => "multiinterior",
                            _ => "multirange",
                        },
                        out
                    ])
                }
                XlObj::RibbonControl { id, tag } => {
                    self.charge(id.len().saturating_add(tag.len()))?;
                    json!(["ribbon", id.as_ref(), tag.as_ref()])
                }
                XlObj::Range(r) | XlObj::Font(r) | XlObj::Interior(r) | XlObj::Rows(r) | XlObj::Columns(r) => json!([
                    match o {
                        XlObj::Range(_) => "range",
                        XlObj::Font(_) => "font",
                        XlObj::Interior(_) => "interior",
                        XlObj::Rows(_) => "rows",
                        _ => "columns",
                    },
                    r.sheet,
                    r.r1,
                    r.c1,
                    r.r2,
                    r.c2
                ]),
            },
            _ => return Err("This object cannot be persisted between VBA requests".into()),
        })
    }
    fn slot(&mut self, s: &Slot) -> Result<Json, String> {
        self.slot_depth(s, 0)
    }
    fn slot_depth(&mut self, s: &Slot, depth: usize) -> Result<Json, String> {
        let s = s.try_borrow().map_err(|_| bad())?;
        let value = self.value(&s.value, depth)?;
        Ok(json!([ty(s.ty), s.array, value, s.auto_new, s.declared, s.event_order, s.fixed_len, s.dynamic_array]))
    }
}

type RecordShape = BTreeMap<String, (Ty, Option<String>, bool, Option<usize>, bool)>;
struct Decoder {
    book_sheets: BTreeMap<u64, Vec<String>>,
    scoped: bool,
    multi_books: bool,
    legacy_bytes: bool,
    raw_strings: bool,
    excel_objects: bool,
    public_records: HashSet<(usize, String)>,
    interfaces: BTreeMap<String, HashSet<String>>,
    records: BTreeMap<(usize, String), RecordShape>,
    record_names: BTreeMap<String, (usize, String)>,
    nodes: Vec<Value>,
    sheets: usize,
    count: usize,
    classes: BTreeMap<u64, (usize, String)>,
}
impl Decoder {
    fn value(&mut self, v: &Json) -> Result<Value, String> {
        self.count += 1;
        if self.count > VALUES {
            return Err(bad());
        }
        let a = v.as_array().filter(|a| !a.is_empty() && a.len() <= 6).ok_or_else(bad)?;
        let t = a.first().and_then(Json::as_str).ok_or_else(bad)?;
        let get = |i| a.get(i).ok_or_else(bad);
        Ok(match t {
            "empty" => Value::Empty,
            "null" => Value::Null,
            "nothing" => Value::Nothing,
            "missing" => Value::Missing,
            "bool" => Value::Bool(get(1)?.as_bool().ok_or_else(bad)?),
            "byte" => Value::Byte(u8::try_from(get(1)?.as_u64().ok_or_else(bad)?).map_err(|_| bad())?),
            "int" => Value::Int(i16::try_from(get(1)?.as_i64().ok_or_else(bad)?).map_err(|_| bad())?),
            "long" => Value::Long(i32::try_from(get(1)?.as_i64().ok_or_else(bad)?).map_err(|_| bad())?),
            "single" => {
                let text = get(1)?.as_str().filter(|s| s.len() == 8).ok_or_else(bad)?;
                let bits = u32::from_str_radix(text, 16).map_err(|_| bad())?;
                if a.len() != 2 || format!("{bits:08x}") != text {
                    return Err(bad());
                }
                Value::Single(crate::vba::single::finite(f32::from_bits(bits)).map_err(|_| bad())?)
            }
            "number" | "date" => {
                let n = get(1)?.as_f64().filter(|v| v.is_finite()).ok_or_else(bad)?;
                if t == "date" { Value::Date(n) } else { Value::Double(n) }
            }
            "longlong" => {
                let text = get(1)?.as_str().filter(|s| s.len() <= 20).ok_or_else(bad)?;
                let n = text.parse::<i64>().map_err(|_| bad())?;
                if usize::BITS != 64 || n.to_string() != text || a.len() != 2 {
                    return Err(bad());
                }
                Value::LongLong(n)
            }
            "decimal" => {
                let text = get(1)?.as_str().filter(|s| s.len() <= 30).ok_or_else(bad)?;
                let n = text.parse::<i128>().map_err(|_| bad())?;
                let scale = get(2)?.as_u64().and_then(|n| u32::try_from(n).ok()).ok_or_else(bad)?;
                if n.to_string() != text || a.len() != 3 {
                    return Err(bad());
                }
                Value::Decimal(crate::vba::decimal::parts(n, scale).map_err(|_| bad())?)
            }
            "currency" => {
                let text = get(1)?.as_str().filter(|s| s.len() <= 20).ok_or_else(bad)?;
                let units = text.parse::<i64>().map_err(|_| bad())?;
                if units.to_string() != text {
                    return Err(bad());
                }
                Value::Currency(super::Currency::from_units(units))
            }
            "error" => {
                if a.len() != 2 {
                    return Err(bad());
                }
                Value::Error(get(1)?.as_u64().and_then(|n| u16::try_from(n).ok()).ok_or_else(bad)?)
            }
            "bstr" if self.raw_strings => {
                let text = get(1)?.as_str().filter(|s| s.len() <= LIMIT).ok_or_else(bad)?;
                let bytes = crate::base64::decode(text).filter(|b| b.len() <= LIMIT).ok_or_else(bad)?;
                if a.len() != 2 || crate::base64::encode(&bytes) != text {
                    return Err(bad());
                }
                Value::Str(crate::vba::text::Text::packed(bytes))
            }
            "str" => Value::str(get(1)?.as_str().ok_or_else(bad)?),
            "ref" => self.nodes.get(get(1)?.as_u64().and_then(|n| usize::try_from(n).ok()).ok_or_else(bad)?).cloned().ok_or_else(bad)?,
            "class" => {
                let id = get(1)?.as_u64().ok_or_else(bad)?;
                let (_, name) =
                    self.classes.get(&id).filter(|(_, name)| get(2).and_then(|n| n.as_str().ok_or_else(bad)) == Ok(name.as_str())).ok_or_else(bad)?;
                let interface = if get(3)?.is_null() {
                    None
                } else {
                    let view = get(3)?.as_str().ok_or_else(bad)?;
                    if !self.interfaces.get(&name.to_ascii_lowercase()).is_some_and(|names| names.contains(&view.to_ascii_lowercase())) {
                        return Err(bad());
                    }
                    Some(view.into())
                };
                Value::Object(Obj::Class(crate::vba::value::ClassRef { id, name: name.as_str().into(), interface }))
            }
            "com" => Value::Object(Obj::Com(crate::com::ComRef::new(get(1)?.as_u64().ok_or_else(bad)?).map_err(|_| bad())?)),
            "ado" => {
                let id = get(1)?.as_u64().ok_or_else(bad)?;
                let index = if get(3)?.is_null() { None } else { Some(get(3)?.as_u64().and_then(|v| usize::try_from(v).ok()).ok_or_else(bad)?) };
                Value::Object(Obj::Ado(crate::ado::AdoRef::new(id, get(2)?.as_str().ok_or_else(bad)?, index).map_err(|_| bad())?))
            }
            "form" => {
                let name = get(1)?.as_str().ok_or_else(bad)?;
                let object = if let Some(control) = get(2)?.as_str() {
                    crate::userforms::control(name, control)
                } else if get(2)?.is_null() {
                    crate::userforms::form(name)
                } else {
                    return Err(bad());
                };
                let Value::Object(Obj::Form(mut object)) = object else {
                    return Err(bad());
                };
                if !get(3)?.is_null() {
                    let kind = get(3)?.as_str().filter(|s| matches!(*s, "pages" | "controls")).ok_or_else(bad)?;
                    if kind == "pages" && object.control.is_none() {
                        return Err(bad());
                    }
                    object.collection = Some(kind.into());
                }
                Value::Object(Obj::Form(object))
            }
            "err" => Value::Object(Obj::Err),
            "debug" => Value::Object(Obj::Debug),
            "application" => Value::Object(Obj::Xl(XlObj::Application)),
            "workbook" => Value::Object(Obj::Xl(XlObj::Workbook)),
            "workbooks" if self.multi_books => Value::Object(Obj::Xl(XlObj::Workbooks)),
            "inworkbook" if self.multi_books && !self.scoped => {
                let id = get(1)?.as_str().and_then(|n| n.parse::<u64>().ok()).filter(|n| *n > 0).ok_or_else(bad)?;
                let count = self.book_sheets.get(&id).ok_or_else(bad)?.len();
                let root = self.sheets;
                self.sheets = count;
                self.scoped = true;
                let value = self.value(get(2)?);
                self.scoped = false;
                self.sheets = root;
                let Value::Object(Obj::Xl(inner)) = value? else {
                    return Err(bad());
                };
                if matches!(inner, XlObj::InWorkbook(..) | XlObj::Application | XlObj::Workbooks) {
                    return Err(bad());
                }
                Value::Object(Obj::Xl(XlObj::InWorkbook(id, Rc::new(inner))))
            }
            "formatCondition" => {
                use crate::excel::conditional_formats::{ConditionPart, ConditionRef};
                if get(1)?.as_array().and_then(|a| a.first()).and_then(Json::as_str) != Some("range") {
                    return Err(bad());
                }
                let Value::Object(Obj::Xl(XlObj::Range(range))) = self.value(get(1)?)? else {
                    return Err(bad());
                };
                let uid = get(2)?.as_str().and_then(|s| s.parse::<u64>().ok()).filter(|n| *n > 0).ok_or_else(bad)?;
                let part = ConditionPart::parse(get(3)?.as_str().ok_or_else(bad)?).ok_or_else(bad)?;
                Value::Object(Obj::Xl(XlObj::FormatCondition(ConditionRef { range, uid, part })))
            }
            "cellFeature" => {
                if get(1)?.as_array().and_then(|a| a.first()).and_then(Json::as_str) != Some("range") {
                    return Err(bad());
                }
                let Value::Object(Obj::Xl(XlObj::Range(r))) = self.value(get(1)?)? else {
                    return Err(bad());
                };
                let k = crate::excel::features::Feature::parse(get(2)?.as_str().ok_or_else(bad)?).ok_or_else(bad)?;
                Value::Object(Obj::Xl(XlObj::Feature(r, k)))
            }
            "borders" => {
                if get(1)?.as_array().and_then(|a| a.first()).and_then(Json::as_str) != Some("range") {
                    return Err(bad());
                }
                let Value::Object(Obj::Xl(XlObj::Range(r))) = self.value(get(1)?)? else {
                    return Err(bad());
                };
                let index = if get(2)?.is_null() {
                    None
                } else {
                    Some(get(2)?.as_u64().and_then(|n| u8::try_from(n).ok()).filter(|n| (5..=12).contains(n)).ok_or_else(bad)?)
                };
                Value::Object(Obj::Xl(XlObj::Borders(r, index)))
            }
            "worksheets" => Value::Object(Obj::Xl(XlObj::Worksheets)),
            "worksheetfunction" => Value::Object(Obj::Xl(XlObj::WorksheetFunction)),
            "shapes" | "shape" => {
                use crate::excel::shapes::{ShapePart, ShapeRef};
                let sheet = get(1)?.as_u64().and_then(|n| usize::try_from(n).ok()).filter(|n| *n < self.sheets).ok_or_else(bad)?;
                if t == "shapes" {
                    Value::Object(Obj::Xl(XlObj::Shapes(sheet)))
                } else {
                    let uid = get(2)?.as_str().and_then(|v| v.parse::<u64>().ok()).filter(|n| *n > 0).ok_or_else(bad)?;
                    let part = get(3)?.as_str().and_then(ShapePart::parse).ok_or_else(bad)?;
                    Value::Object(Obj::Xl(XlObj::Shape(ShapeRef { sheet, uid, part })))
                }
            }
            "chartobjects" | "chart" => {
                use crate::excel::charts::{ChartKindRef, ChartRef};
                let sheet = get(1)?.as_u64().and_then(|n| usize::try_from(n).ok()).filter(|s| *s < self.sheets).ok_or_else(bad)?;
                if t == "chartobjects" {
                    Value::Object(Obj::Xl(XlObj::ChartObjects(sheet)))
                } else {
                    let uid = get(2)?.as_str().and_then(|s| s.parse::<u64>().ok()).filter(|n| *n > 0).ok_or_else(bad)?;
                    let kind = get(3)?.as_str().and_then(ChartKindRef::parse).ok_or_else(bad)?;
                    let series = get(4)?.as_str().and_then(|s| s.parse::<u64>().ok()).ok_or_else(bad)?;
                    if (kind == ChartKindRef::Series) != (series > 0) {
                        return Err(bad());
                    }
                    Value::Object(Obj::Xl(XlObj::Chart(ChartRef { sheet, uid, kind, series })))
                }
            }
            "pivotcaches" => Value::Object(Obj::Xl(XlObj::PivotCaches)),
            "pivotcache" => {
                use crate::excel::pivots::PivotCacheRef;
                let id = get(1)?.as_u64().and_then(|n| u32::try_from(n).ok()).ok_or_else(bad)?;
                let source = get(2)?.as_str().filter(|s| s.len() <= 65_536).ok_or_else(bad)?;
                Value::Object(Obj::Xl(XlObj::PivotCache(PivotCacheRef::new(id, source))))
            }
            "pivottables" => {
                let sheet = get(1)?.as_u64().and_then(|n| usize::try_from(n).ok()).filter(|s| *s < self.sheets).ok_or_else(bad)?;
                Value::Object(Obj::Xl(XlObj::PivotTables(sheet)))
            }
            "pivot" => {
                use crate::excel::pivots::{PivotKindRef, PivotRef};
                let sheet = get(1)?.as_u64().and_then(|n| usize::try_from(n).ok()).filter(|s| *s < self.sheets).ok_or_else(bad)?;
                let id = get(2)?.as_u64().and_then(|n| u32::try_from(n).ok()).filter(|n| *n > 0).ok_or_else(bad)?;
                let kind = get(3)?.as_str().and_then(PivotKindRef::parse).ok_or_else(bad)?;
                let field = get(4)?.as_str().filter(|s| s.len() <= 255).ok_or_else(bad)?;
                let item = get(5)?.as_str().filter(|s| s.len() <= 65_536).ok_or_else(bad)?;
                Value::Object(Obj::Xl(XlObj::Pivot(PivotRef { sheet, id, kind, field: field.into(), item: item.into() })))
            }
            "listobjects" => {
                let s = get(1)?.as_u64().and_then(|n| usize::try_from(n).ok()).filter(|s| *s < self.sheets).ok_or_else(bad)?;
                Value::Object(Obj::Xl(XlObj::ListObjects(s)))
            }
            "table" => {
                use crate::excel::tables::{TableKind, TableRef};
                let sheet = get(1)?.as_u64().and_then(|n| usize::try_from(n).ok()).filter(|s| *s < self.sheets).ok_or_else(bad)?;
                let uid = get(2)?.as_str().and_then(|s| s.parse::<u64>().ok()).filter(|n| *n > 0).ok_or_else(bad)?;
                let kind = get(3)?.as_str().and_then(TableKind::parse).ok_or_else(bad)?;
                let index = get(4)?.as_u64().and_then(|n| u32::try_from(n).ok()).filter(|i| *i < crate::excel::MAX_ROWS).ok_or_else(bad)?;
                if matches!(kind, TableKind::Column | TableKind::Filter) && index >= crate::excel::MAX_COLS {
                    return Err(bad());
                }
                let shape = get(5)?.as_str().and_then(|s| s.parse::<u64>().ok()).filter(|n| *n > 0).ok_or_else(bad)?;
                Value::Object(Obj::Xl(XlObj::Table(TableRef { sheet, uid, kind, index, shape })))
            }
            "names" | "definedname" => {
                let sheet = if get(1)?.is_null() {
                    None
                } else {
                    Some(get(1)?.as_u64().and_then(|n| usize::try_from(n).ok()).filter(|i| *i < self.sheets).ok_or_else(bad)?)
                };
                let o = if t == "names" {
                    XlObj::Names(sheet)
                } else {
                    let name = get(2)?.as_str().filter(|n| !n.is_empty() && n.chars().count() <= 255).ok_or_else(bad)?;
                    XlObj::DefinedName { sheet, name: name.into() }
                };
                Value::Object(Obj::Xl(o))
            }
            "autofilter" | "filters" | "filter" => {
                let sheet = get(1)?.as_u64().and_then(|n| usize::try_from(n).ok()).filter(|i| *i < self.sheets).ok_or_else(bad)?;
                let o = match t {
                    "autofilter" => XlObj::AutoFilter(sheet),
                    "filters" => XlObj::Filters(sheet),
                    _ => XlObj::Filter(sheet, get(2)?.as_u64().and_then(|n| u32::try_from(n).ok()).filter(|n| *n < crate::excel::MAX_COLS).ok_or_else(bad)?),
                };
                Value::Object(Obj::Xl(o))
            }
            "multirange" | "areas" | "multifont" | "multiinterior" => {
                let a = get(1)?.as_array().filter(|a| !a.is_empty() && a.len() <= 65_536).ok_or_else(bad)?;
                let mut ranges = Vec::new();
                for v in a {
                    if v.get(0).and_then(Json::as_str) != Some("range") {
                        return Err(bad());
                    }
                    match self.value(v)? {
                        Value::Object(Obj::Xl(XlObj::Range(r))) => ranges.push(r),
                        _ => return Err(bad()),
                    }
                }
                Value::Object(Obj::Xl(match t {
                    "areas" => XlObj::Areas(ranges.into()),
                    "multifont" => XlObj::MultiFont(ranges.into()),
                    "multiinterior" => XlObj::MultiInterior(ranges.into()),
                    _ => XlObj::MultiRange(ranges.into()),
                }))
            }
            "ribbon" => {
                Value::Object(Obj::Xl(XlObj::RibbonControl { id: get(1)?.as_str().ok_or_else(bad)?.into(), tag: get(2)?.as_str().ok_or_else(bad)?.into() }))
            }
            "pagesetup" if self.excel_objects => {
                let i = get(1)?.as_u64().and_then(|n| usize::try_from(n).ok()).filter(|n| *n < self.sheets).ok_or_else(bad)?;
                Value::Object(Obj::Xl(XlObj::PageSetup(i)))
            }
            "worksheet" => {
                let i = get(1)?.as_u64().and_then(|i| usize::try_from(i).ok()).filter(|i| *i < self.sheets).ok_or_else(bad)?;
                Value::Object(Obj::Xl(XlObj::Worksheet(i)))
            }
            "range" | "font" | "interior" | "rows" | "columns" => {
                let i = get(1)?.as_u64().and_then(|i| usize::try_from(i).ok()).filter(|i| *i < self.sheets).ok_or_else(bad)?;
                let n = |i| -> Result<u32, String> { u32::try_from(get(i)?.as_u64().ok_or_else(bad)?).map_err(|_| bad()) };
                let r = XlRange { sheet: i, r1: n(2)?, c1: n(3)?, r2: n(4)?, c2: n(5)? };
                if r.r1 > r.r2 || r.c1 > r.c2 || r.r2 >= crate::excel::MAX_ROWS || r.c2 >= crate::excel::MAX_COLS {
                    return Err(bad());
                }
                Value::Object(Obj::Xl(match t {
                    "range" => XlObj::Range(r),
                    "font" => XlObj::Font(r),
                    "interior" => XlObj::Interior(r),
                    "rows" => XlObj::Rows(r),
                    _ => XlObj::Columns(r),
                }))
            }
            _ => return Err(bad()),
        })
    }
    fn slot(&mut self, v: &Json) -> Result<Slot, String> {
        let a = v.as_array().filter(|a| a.len() == 8).ok_or_else(bad)?;
        let ty = read_ty(a.first().ok_or_else(bad)?)?;
        let array = a.get(1).and_then(Json::as_bool).ok_or_else(bad)?;
        let value = self.value(a.get(2).ok_or_else(bad)?)?;
        let dynamic_array = a.get(7).and_then(Json::as_bool).ok_or_else(bad)?;
        if dynamic_array && !array {
            return Err(bad());
        }
        let name = |i: usize| -> Result<Option<String>, String> {
            let v = a.get(i).ok_or_else(bad)?;
            if v.is_null() { Ok(None) } else { Ok(Some(v.as_str().filter(|s| s.len() <= 256).ok_or_else(bad)?.to_string())) }
        };
        let declared = name(4)?;
        let legacy_byte = self.legacy_bytes && ty == Ty::Integer && declared.as_deref().is_some_and(|n| n.eq_ignore_ascii_case("Byte"));
        let ty = if legacy_byte { Ty::Byte } else { ty };
        let value = if legacy_byte && !array { read_v15_byte(value)? } else { value };
        let event_order = if a.get(5).ok_or_else(bad)?.is_null() { None } else { Some(a.get(5).and_then(Json::as_u64).ok_or_else(bad)?) };
        let fixed_len = if a.get(6).ok_or_else(bad)?.is_null() {
            None
        } else {
            Some(a.get(6).and_then(Json::as_u64).and_then(|n| usize::try_from(n).ok()).filter(|n| (1..=65526).contains(n)).ok_or_else(bad)?)
        };
        if fixed_len.is_some() && ty != Ty::String {
            return Err(bad());
        }

        let valid = |value: &Value| -> bool {
            match (ty, value) {
                (Ty::Variant, Value::Record(r)) => self.public_records.contains(&(r.module, r.name.to_ascii_lowercase())),
                (Ty::Variant, v) => self.boxed_value(v, 0),
                (Ty::String, Value::Str(s)) => fixed_len.is_none_or(|n| s.encode_utf16().count() == n),
                (Ty::Byte, Value::Byte(_))
                | (Ty::Integer, Value::Int(_))
                | (Ty::Long, Value::Long(_))
                | (Ty::LongLong, Value::LongLong(_))
                | (Ty::Single, Value::Single(_))
                | (Ty::Double, Value::Double(_))
                | (Ty::Currency, Value::Currency(_))
                | (Ty::Date, Value::Date(_))
                | (Ty::Boolean, Value::Bool(_)) => true,
                (Ty::Object, Value::Object(Obj::Class(c))) => match declared.as_ref().filter(|n| self.interfaces.contains_key(&n.to_ascii_lowercase())) {
                    Some(n) if n.eq_ignore_ascii_case(&c.name) => c.interface.is_none(),
                    Some(n) => c.interface.as_ref().is_some_and(|i| i.eq_ignore_ascii_case(n)),
                    None => true,
                },
                (Ty::Object, Value::Object(_) | Value::Nothing) => true,
                (Ty::Record, Value::Record(r)) => declared
                    .as_ref()
                    .and_then(|n| self.record_names.get(&n.to_ascii_lowercase()))
                    .is_some_and(|(mi, n)| r.module == *mi && r.name.eq_ignore_ascii_case(n)),
                _ => false,
            }
        };
        let valid = if array {
            match &value {
                Value::Empty => dynamic_array,
                Value::Array(a) => {
                    let a = a.borrow();
                    let expected = if ty == Ty::Long && super::ty_of(declared.as_deref()) == Ty::Object {
                        "Long"
                    } else {
                        declared.as_deref().unwrap_or(super::state_type_name(ty))
                    };
                    a.element.as_deref().is_none_or(|n| n.eq_ignore_ascii_case(expected)) && a.data.iter().all(valid)
                }
                _ => false,
            }
        } else {
            valid(&value)
        };
        if !valid {
            return Err(bad());
        }
        Ok(Rc::new(RefCell::new(Var {
            event_order,
            fixed_len,
            record_field: false,
            element: None,
            value,
            ty,
            array,
            dynamic_array,
            auto_new: name(3)?,
            declared,
        })))
    }
    fn boxed_value(&self, value: &Value, depth: usize) -> bool {
        if depth > 64 {
            return false;
        }
        match value {
            Value::Record(r) => self.public_records.contains(&(r.module, r.name.to_ascii_lowercase())),
            Value::Array(a) => {
                let a = a.borrow();
                if let Some(name) = &a.element
                    && let Some(id) = self.record_names.get(&name.to_ascii_lowercase())
                    && !self.public_records.contains(id)
                {
                    return false;
                }
                a.data.iter().all(|v| self.boxed_value(v, depth + 1))
            }
            _ => true,
        }
    }
    fn array_metadata(&self, element: Option<&str>, data: &[Value]) -> Result<(), String> {
        let name = element.unwrap_or("Variant").to_ascii_lowercase();
        if let Some((mi, n)) = self.record_names.get(&name) {
            if !data.iter().all(|v| matches!(v,Value::Record(r)if r.module==*mi&&r.name.eq_ignore_ascii_case(n))) {
                return Err(bad());
            }
            return Ok(());
        }
        let known = matches!(
            name.as_str(),
            "variant"
                | "byte"
                | "integer"
                | "long"
                | "longptr"
                | "longlong"
                | "single"
                | "double"
                | "currency"
                | "string"
                | "date"
                | "boolean"
                | "object"
                | "collection"
                | "dictionary"
                | "range"
                | "worksheet"
                | "workbook"
                | "application"
                | "worksheets"
                | "font"
                | "interior"
                | "userform"
        ) || self.interfaces.contains_key(&name);
        if !known {
            return Err(bad());
        }
        let valid = |v: &Value| match name.as_str() {
            "variant" => match v {
                Value::Record(r) => self.public_records.contains(&(r.module, r.name.to_ascii_lowercase())),
                _ => true,
            },
            "byte" => matches!(v, Value::Byte(_)),
            "integer" => matches!(v, Value::Int(_)),
            "long" => matches!(v, Value::Long(_)),
            "longptr" if usize::BITS == 32 => matches!(v, Value::Long(_)),
            "longptr" | "longlong" => usize::BITS == 64 && matches!(v, Value::LongLong(_)),
            "single" => matches!(v, Value::Single(_)),
            "double" => matches!(v, Value::Double(_)),
            "currency" => matches!(v, Value::Currency(_)),
            "string" => matches!(v, Value::Str(_)),
            "date" => matches!(v, Value::Date(_)),
            "boolean" => matches!(v, Value::Bool(_)),
            _ => matches!(v, Value::Object(_) | Value::Nothing),
        };
        if !data.iter().all(valid) {
            return Err(bad());
        }
        Ok(())
    }
    fn node(&mut self, v: &Json) -> Result<(), String> {
        let a = v.as_array().ok_or_else(bad)?;
        let get = |i| a.get(i).ok_or_else(bad);
        let value = match get(0)?.as_str() {
            Some("array") => {
                let b = get(1)?.as_array().filter(|a| a.len() <= 60).ok_or_else(bad)?;
                let bounds = b
                    .iter()
                    .map(|b| {
                        let b = b.as_array().filter(|b| b.len() == 2).ok_or_else(bad)?;
                        Ok((b.first().and_then(Json::as_i64).ok_or_else(bad)?, b.get(1).and_then(Json::as_i64).ok_or_else(bad)?))
                    })
                    .collect::<Result<Vec<_>, String>>()?;
                let mut count = usize::from(!bounds.is_empty());
                for (lo, hi) in &bounds {
                    let len = hi.checked_sub(*lo).and_then(|v| v.checked_add(1)).and_then(|v| usize::try_from(v).ok()).ok_or_else(bad)?;
                    count = count.checked_mul(len).filter(|v| *v <= VALUES).ok_or_else(bad)?;
                }
                let element = if get(3)?.is_null() { None } else { Some(get(3)?.as_str().filter(|s| s.len() <= 256).ok_or_else(bad)?.to_string()) };
                let legacy_byte = self.legacy_bytes && element.as_deref().is_some_and(|n| n.eq_ignore_ascii_case("Byte"));
                let items = get(2)?.as_array().filter(|d| d.len() == count).ok_or_else(bad)?;
                let mut data = Vec::with_capacity(count);
                for item in items {
                    let value = self.value(item)?;
                    data.push(if legacy_byte { read_v15_byte(value)? } else { value });
                }
                self.array_metadata(element.as_deref(), &data)?;
                Value::Array(Rc::new(RefCell::new(Array { bounds, data, element, ..Array::default() })))
            }
            Some("record") => {
                let module = get(1)?.as_u64().and_then(|n| usize::try_from(n).ok()).ok_or_else(bad)?;
                let name = get(2)?.as_str().filter(|s| s.len() <= 256).ok_or_else(bad)?;
                let shape = self.records.get(&(module, name.to_ascii_lowercase())).cloned().ok_or_else(bad)?;
                let entries = get(3)?.as_array().filter(|a| a.len() == shape.len()).ok_or_else(bad)?;
                let mut fields = HashMap::new();
                for entry in entries {
                    let row = entry.as_array().filter(|a| a.len() == 2).ok_or_else(bad)?;
                    let key = identifier(row.first().ok_or_else(bad)?)?;
                    let expected = shape.get(&key).ok_or_else(bad)?;
                    let slot = self.slot(row.get(1).ok_or_else(bad)?)?;
                    {
                        let v = slot.borrow();
                        if (v.ty, v.declared.clone(), v.array, v.fixed_len, v.dynamic_array) != *expected || v.auto_new.is_some() || v.event_order.is_some() {
                            return Err(bad());
                        }
                    }
                    slot.borrow_mut().record_field = true;
                    if fields.insert(key, slot).is_some() {
                        return Err(bad());
                    }
                }
                Value::Record(Rc::new(crate::vba::value::Record { module, name: name.into(), fields }))
            }
            Some("dictionary") => {
                let mut d = super::super::dictionary::Dictionary {
                    mode: get(1)?.as_i64().filter(|n| matches!(n, 0 | 1)).ok_or_else(bad)? as i32,
                    ..Default::default()
                };
                let entries = get(2)?.as_array().filter(|a| a.len() <= super::super::dictionary::MAX_ITEMS).ok_or_else(bad)?;
                for entry in entries {
                    let row = entry.as_array().filter(|a| a.len() == 2).ok_or_else(bad)?;
                    let key = self.value(row.first().ok_or_else(bad)?)?;
                    let value = self.value(row.get(1).ok_or_else(bad)?)?;
                    d.add(key, value).map_err(|e| e.description)?;
                }
                Value::Object(Obj::Dictionary(Rc::new(RefCell::new(d))))
            }
            Some("collection") => {
                let items = get(1)?.as_array().filter(|a| a.len() <= VALUES).ok_or_else(bad)?;
                let mut keys = HashSet::new();
                let mut data = Vec::new();
                for item in items {
                    let item = item.as_array().filter(|a| a.len() == 2).ok_or_else(bad)?;
                    let key = item.first().ok_or_else(bad)?;
                    let key = if key.is_null() { None } else { Some(key.as_str().ok_or_else(bad)?.to_string()) };
                    if let Some(k) = &key
                        && !keys.insert(k.to_ascii_lowercase())
                    {
                        return Err(bad());
                    }
                    data.push((key, self.value(item.get(1).ok_or_else(bad)?)?));
                }
                Value::Object(Obj::Collection(Rc::new(RefCell::new(data))))
            }
            _ => return Err(bad()),
        };
        self.nodes.push(value);
        Ok(())
    }
}

impl Interp<'_> {
    pub fn export_state(&self) -> Result<Json, String> {
        let mut e = Encoder::default();
        if let Model::Excel(x) = &self.model {
            e.owner_uid = x.owner_uid;
            e.relocations = x.relocations.clone();
            for (id, book) in &x.books {
                for name in &book.sheets {
                    e.names(&[name])?;
                }
                e.book_sheets.insert(*id, book.sheets.clone());
            }
        }

        let mut globals = Vec::new();
        let mut statics = Vec::new();
        let mut instances = Vec::new();
        for (mi, vars) in self.globals.iter().enumerate() {
            let module = self.prog.modules.get(mi).ok_or_else(bad)?;
            for (name, slot) in sorted(vars) {
                e.names(&[&module.name, name])?;
                globals.push(json!([module.name, name, e.slot(slot)?]));
            }
        }
        let mut keys = self.statics.keys().collect::<Vec<_>>();
        keys.sort();
        for (owner, mi, pi, name) in keys {
            let m = self.prog.modules.get(*mi).ok_or_else(bad)?;
            let p = m.procs.get(*pi).ok_or_else(bad)?;
            e.names(&[&m.name, &p.name, name])?;
            statics.push(json!([owner, m.name, p.name, name, e.slot(self.statics.get(&(*owner, *mi, *pi, name.clone())).ok_or_else(bad)?)?]));
        }
        for (id, i) in &self.instances {
            let module = self.prog.modules.get(i.module).ok_or_else(bad)?;
            e.names(&[&module.name])?;
            let mut vars = Vec::new();
            for (name, slot) in sorted(&i.vars) {
                e.names(&[name])?;
                vars.push(json!([name, e.slot(slot)?]));
            }
            instances.push(json!([id, module.name, i.terminated, vars]));
        }
        let sheets = match &self.model {
            Model::Excel(x) => {
                for name in &x.sheets {
                    e.names(&[name])?;
                }
                x.sheets.clone()
            }
            _ => Vec::new(),
        };
        let find_state = match &self.model {
            Model::Excel(x) => x.find_state.clone(),
            _ => Json::Null,
        };
        let books = e.book_sheets.iter().filter(|(uid,_)|e.used_books.contains(uid)).map(|(uid, sheets)| json!({"uid":uid.to_string(),"sheets":sheets,"findState":match &self.model {Model::Excel(x)=>x.books.get(uid).map(|b|b.find_state.clone()).unwrap_or(Json::Null),_=>Json::Null}})).collect::<Vec<_>>();
        let state = json!({"books":books,"version":22,"randomState":self.rnd,"globals":globals,"statics":statics,"instances":instances,"nodes":e.nodes,"sheets":sheets,"nextInstance":self.next_instance,"nextEvent":self.next_event,"findState":find_state,"eventsDisabled":matches!(&self.model,Model::Excel(x) if x.events_disabled)});
        if serde_json::to_vec(&state).map_err(|e| e.to_string())?.len() > LIMIT {
            return Err("VBA runtime checkpoint exceeds 4 MiB".into());
        }
        Ok(state)
    }
    pub fn import_state(&mut self, state: &Json) -> Result<(), String> {
        if state.is_null() {
            return Ok(());
        }
        if serde_json::to_vec(state).map_err(|e| e.to_string())?.len() > LIMIT {
            return Err(bad());
        }
        let legacy_bytes = match state.get("version").and_then(Json::as_u64) {
            Some(15) => true,
            Some(16..=22) => false,
            _ => return Err(bad()),
        };
        let random_state = match state.get("randomState") {
            Some(v) => v.as_u64().filter(|n| *n != 0).ok_or_else(bad)?,
            None => super::super::random::DEFAULT,
        };
        let list = |key| state.get(key).and_then(Json::as_array).filter(|a| a.len() <= VALUES).ok_or_else(bad);
        let sheets =
            list("sheets")?.iter().map(|s| s.as_str().filter(|s| s.len() <= 256).map(str::to_string).ok_or_else(bad)).collect::<Result<Vec<_>, _>>()?;
        let rows = list("instances")?;
        if rows.len() > super::classes::MAX_INSTANCES {
            return Err(bad());
        }
        let mut types = BTreeMap::new();
        for row in rows {
            let a = row.as_array().filter(|a| a.len() == 4).ok_or_else(bad)?;
            let id = a.first().and_then(Json::as_u64).filter(|id| *id > 0 && *id < u64::MAX).ok_or_else(bad)?;
            let module = a.get(1).and_then(Json::as_str).and_then(|name| self.module_index(name)).filter(|mi| self.classes.contains(mi)).ok_or_else(bad)?;
            let name = self.prog.modules.get(module).ok_or_else(bad)?.name.clone();
            if types.insert(id, (module, name)).is_some() {
                return Err(bad());
            }
        }
        let next = state.get("nextInstance").and_then(Json::as_u64).filter(|id| *id > 0 && types.keys().all(|key| key < id)).ok_or_else(bad)?;
        let mut records = BTreeMap::new();
        let mut record_names = BTreeMap::new();
        for (mi, m) in self.prog.modules.iter().enumerate() {
            for record in &m.records {
                let mut fields = RecordShape::new();
                for f in &record.fields {
                    fields.insert(
                        f.name.to_ascii_lowercase(),
                        (
                            self.declared_ty(mi, f.ty.as_deref()).map_err(|_| bad())?,
                            self.canonical_type(mi, f.ty.as_deref()).map_err(|_| bad())?,
                            f.dims.is_some(),
                            f.fixed_len.as_ref().map(|e| self.fixed_length(mi, e).map_err(|_| bad())).transpose()?,
                            f.dims.as_ref().is_some_and(Vec::is_empty),
                        ),
                    );
                }
                record_names.insert(format!("{}.{}", m.name, record.name).to_ascii_lowercase(), (mi, record.name.to_ascii_lowercase()));
                records.insert((mi, record.name.to_ascii_lowercase()), fields);
            }
        }
        let interfaces =
            self.prog.modules.iter().map(|m| (m.name.to_ascii_lowercase(), m.implements.iter().map(|n| n.to_ascii_lowercase()).collect())).collect();
        let public_records = self
            .prog
            .modules
            .iter()
            .enumerate()
            .filter(|(mi, m)| self.classes.contains(mi) && m.exposed)
            .flat_map(|(mi, m)| m.records.iter().filter(|r| r.public).map(move |r| (mi, r.name.to_ascii_lowercase())))
            .collect();
        let mut book_sheets = BTreeMap::new();
        if state.get("version").and_then(Json::as_u64) >= Some(21) {
            for book in state.get("books").and_then(Json::as_array).filter(|a| a.len() <= 64).ok_or_else(bad)? {
                let uid = book.get("uid").and_then(Json::as_str).and_then(|n| n.parse::<u64>().ok()).filter(|n| *n > 0).ok_or_else(bad)?;
                let names = book
                    .get("sheets")
                    .and_then(Json::as_array)
                    .filter(|a| a.len() <= 1024)
                    .ok_or_else(bad)?
                    .iter()
                    .map(|n| n.as_str().filter(|n| n.len() <= 256).map(str::to_owned).ok_or_else(bad))
                    .collect::<Result<Vec<_>, _>>()?;
                if book_sheets.insert(uid, names).is_some() {
                    return Err(bad());
                }
            }
        }
        let mut d = Decoder {
            book_sheets: book_sheets.clone(),
            scoped: false,
            multi_books: state.get("version").and_then(Json::as_u64) >= Some(21),
            raw_strings: state.get("version").and_then(Json::as_u64).is_some_and(|n| n >= 19),
            excel_objects: state.get("version").and_then(Json::as_u64).is_some_and(|n| n >= 20),
            legacy_bytes,
            public_records,
            interfaces,
            record_names,
            records,
            nodes: Vec::new(),
            sheets: sheets.len(),
            count: 0,
            classes: types,
        };
        for node in list("nodes")? {
            d.node(node)?;
        }
        let mut globals = Vec::new();
        let mut statics = HashMap::new();
        let mut instances = BTreeMap::new();
        let mut seen = HashSet::new();
        for row in list("globals")? {
            let a = row.as_array().filter(|a| a.len() == 3).ok_or_else(bad)?;
            let mi = a.first().and_then(Json::as_str).and_then(|name| self.module_index(name)).ok_or_else(bad)?;
            let name = identifier(a.get(1).ok_or_else(bad)?)?;
            if !self.globals.get(mi).is_some_and(|g| g.contains_key(&name)) || !seen.insert((mi, name.clone())) {
                return Err(bad());
            }
            globals.push((mi, name, d.slot(a.get(2).ok_or_else(bad)?)?));
        }
        for row in list("statics")? {
            let a = row.as_array().filter(|a| a.len() == 5).ok_or_else(bad)?;
            let owner = a.first().ok_or_else(bad)?;
            let owner = if owner.is_null() { None } else { Some(owner.as_u64().ok_or_else(bad)?) };
            let mi = a.get(1).and_then(Json::as_str).and_then(|n| self.module_index(n)).ok_or_else(bad)?;
            if owner.is_some_and(|id| d.classes.get(&id).is_none_or(|(m, _)| *m != mi)) {
                return Err(bad());
            }
            let pi = a
                .get(2)
                .and_then(Json::as_str)
                .and_then(|name| self.prog.modules.get(mi)?.procs.iter().position(|p| p.name.eq_ignore_ascii_case(name)))
                .ok_or_else(bad)?;
            let name = identifier(a.get(3).ok_or_else(bad)?)?;
            if statics.insert((owner, mi, pi, name), d.slot(a.get(4).ok_or_else(bad)?)?).is_some() {
                return Err(bad());
            }
        }
        for row in rows {
            let a = row.as_array().ok_or_else(bad)?;
            let id = a.first().and_then(Json::as_u64).ok_or_else(bad)?;
            let (module, _) = d.classes.get(&id).ok_or_else(bad)?;
            let module = *module;
            let terminated = a.get(2).and_then(Json::as_bool).ok_or_else(bad)?;
            let fields = a.get(3).and_then(Json::as_array).ok_or_else(bad)?;
            let m = self.prog.modules.get(module).ok_or_else(bad)?;
            if fields.len() != m.vars.len() {
                return Err(bad());
            }
            let mut vars = HashMap::new();
            for field in fields {
                let a = field.as_array().filter(|a| a.len() == 2).ok_or_else(bad)?;
                let name = identifier(a.first().ok_or_else(bad)?)?;
                if !m.vars.iter().any(|(decl, _)| decl.name.eq_ignore_ascii_case(&name)) || vars.insert(name, d.slot(a.get(1).ok_or_else(bad)?)?).is_some() {
                    return Err(bad());
                }
            }
            instances.insert(id, super::classes::Instance { module, vars, terminated });
        }
        let next_event = state.get("nextEvent").and_then(Json::as_u64).filter(|n| *n > 0).ok_or_else(bad)?;
        let mut fixed_lengths = HashMap::new();
        for (mi, m) in self.prog.modules.iter().enumerate() {
            for (d, _) in &m.vars {
                fixed_lengths.insert((mi, d.name.to_ascii_lowercase()), d.fixed_len.as_ref().map(|e| self.fixed_length(mi, e).map_err(|_| bad())).transpose()?);
            }
        }
        for ((_, mi, pi, name), slot) in &statics {
            let p = self.prog.modules.get(*mi).and_then(|m| m.procs.get(*pi)).ok_or_else(bad)?;
            let decl = static_declaration(p, name).ok_or_else(bad)?;
            let fixed_len = decl.fixed_len.as_ref().map(|e| self.fixed_length(*mi, e).map_err(|_| bad())).transpose()?;
            let ty = self.declared_ty(*mi, decl.ty.as_deref()).map_err(|_| bad())?;
            let v = slot.borrow();
            if v.ty != ty
                || v.declared != self.canonical_type(*mi, decl.ty.as_deref()).map_err(|_| bad())?
                || v.fixed_len != fixed_len
                || v.auto_new != decl.new_object.then(|| decl.ty.clone()).flatten()
                || (v.array != decl.dims.is_some() && !(ty == Ty::Variant && v.array))
                || v.dynamic_array != (decl.dims.as_ref().is_some_and(Vec::is_empty) || (decl.dims.is_none() && v.array))
            {
                return Err(bad());
            }
        }
        let mut orders = HashSet::new();
        let validate = |mi: usize, name: &str, s: &Slot, orders: &mut HashSet<u64>| -> Result<(), String> {
            let d = self.prog.modules.get(mi).and_then(|m| m.vars.iter().find(|(d, _)| d.name.eq_ignore_ascii_case(name))).map(|(d, _)| d).ok_or_else(bad)?;
            let v = s.borrow();
            let expected_ty = self.declared_ty(mi, d.ty.as_deref()).map_err(|_| bad())?;
            let expected_name = self.canonical_type(mi, d.ty.as_deref()).map_err(|_| bad())?;
            let auto_new = d.new_object.then(|| d.ty.clone()).flatten();
            // A checkpoint cannot rewrite a declaration or introduce lazy construction.
            if v.ty != expected_ty
                || v.declared != expected_name
                || v.auto_new != auto_new
                || (v.array != d.dims.is_some() && !(expected_ty == Ty::Variant && v.array))
                || v.dynamic_array != (d.dims.as_ref().is_some_and(Vec::is_empty) || (d.dims.is_none() && v.array))
            {
                return Err(bad());
            }
            if d.with_events != v.event_order.is_some() || v.fixed_len != fixed_lengths.get(&(mi, name.to_ascii_lowercase())).copied().flatten() {
                return Err(bad());
            }
            if let Some(order) = v.event_order {
                if v.array || v.auto_new.is_some() || v.ty != Ty::Object || v.declared != d.ty {
                    return Err(bad());
                }
                match &v.value {
                    Value::Nothing if order == 0 => {}
                    Value::Object(Obj::Class(c))
                        if order > 0
                            && order < next_event
                            && orders.insert(order)
                            && c.interface.is_none()
                            && d.ty.as_ref().is_some_and(|n| n.eq_ignore_ascii_case(&c.name)) => {}
                    _ => return Err(bad()),
                }
            }
            self.validate_class_type(v.declared.as_deref(), &v.value).map_err(|_| bad())?;
            Ok(())
        };
        if globals.len() != self.globals.iter().map(HashMap::len).sum::<usize>() {
            return Err(bad());
        }
        for (mi, name, s) in &globals {
            validate(*mi, name, s, &mut orders)?;
        }
        for i in instances.values() {
            for (name, s) in &i.vars {
                validate(i.module, name, s, &mut orders)?;
            }
        }
        if statics.values().any(|s| s.borrow().event_order.is_some()) {
            return Err(bad());
        }
        let events_disabled = state.get("eventsDisabled").and_then(Json::as_bool).ok_or_else(bad)?;
        // Nothing in Session/VM changes until all identities, nodes and fields have validated.
        for (mi, name, slot) in globals {
            self.globals.get_mut(mi).ok_or_else(bad)?.insert(name, slot);
        }
        self.rnd = random_state;
        self.statics = statics;
        self.instances = instances;
        self.next_instance = next;
        self.next_event = next_event;
        if let Model::Excel(x) = &mut self.model {
            x.sheets = sheets;
            x.books = book_sheets
                .into_iter()
                .map(|(uid, sheets)| {
                    let mut book = crate::excel::Excel::default();
                    book.sheets = sheets;
                    book.owner_uid = Some(uid);
                    book.bound = true;
                    book.find_state = state
                        .get("books")
                        .and_then(Json::as_array)
                        .and_then(|a| a.iter().find(|v| v.get("uid").and_then(Json::as_str) == Some(uid.to_string().as_str())))
                        .and_then(|b| b.get("findState"))
                        .filter(|v| v.is_object())
                        .cloned()
                        .unwrap_or(Json::Null);
                    (uid, book)
                })
                .collect();
            x.events_disabled = events_disabled;
            x.find_state = state.get("findState").filter(|v| v.is_object()).cloned().unwrap_or(Json::Null);
        }
        Ok(())
    }
    pub(super) fn reset_form_state(&mut self, name: &str) {
        if let Some(mi) = self.module_index(name) {
            let fresh = Interp::for_app(self.prog, self.host, self.model.app());
            if let (Some(dst), Some(src)) = (self.globals.get_mut(mi), fresh.globals.get(mi)) {
                *dst = src.clone();
            }
            self.statics.retain(|(_, m, _, _), _| *m != mi);
        }
    }
}
// Declarations inside structured blocks have procedure scope. Use an explicit work
// stack so checkpoint validation cannot add unbounded recursive AST traversal.
fn static_declaration<'a>(p: &'a crate::vba::ast::Proc, name: &str) -> Option<&'a crate::vba::ast::VarDecl> {
    use crate::vba::ast::Stmt;
    let mut pending = vec![p.body.as_slice()];
    while let Some(body) = pending.pop() {
        for line in body {
            match &line.stmt {
                Stmt::Static(decls) | Stmt::Dim(decls) if p.is_static || matches!(line.stmt, Stmt::Static(_)) => {
                    if let Some(d) = decls.iter().find(|d| d.name.eq_ignore_ascii_case(name)) {
                        return Some(d);
                    }
                }
                Stmt::If { branches, otherwise } => {
                    for (_, body) in branches {
                        pending.push(body);
                    }
                    if let Some(body) = otherwise {
                        pending.push(body);
                    }
                }
                Stmt::Select { cases, otherwise, .. } => {
                    for (_, body) in cases {
                        pending.push(body);
                    }
                    if let Some(body) = otherwise {
                        pending.push(body);
                    }
                }
                Stmt::For { body, .. } | Stmt::ForEach { body, .. } | Stmt::Do { body, .. } | Stmt::While { body, .. } | Stmt::With { body, .. } => {
                    pending.push(body)
                }
                _ => {}
            }
        }
    }
    None
}
fn sorted(vars: &HashMap<String, Slot>) -> Vec<(&String, &Slot)> {
    let mut items = vars.iter().collect::<Vec<_>>();
    items.sort_by(|a, b| a.0.cmp(b.0));
    items
}
fn identifier(value: &Json) -> Result<String, String> {
    value.as_str().filter(|s| !s.is_empty() && s.len() <= 256).map(str::to_ascii_lowercase).ok_or_else(bad)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fakehost::Book;
    #[derive(Default)]
    struct TestHost(Book);
    impl crate::host::Host for TestHost {
        fn call(&mut self, method: &str, params: Json) -> Result<Json, crate::host::HostError> {
            self.0.handle(method, &params).map_err(|(code, message, data)| crate::host::HostError { code, message, data })
        }
    }
    impl std::ops::Deref for TestHost {
        type Target = Book;
        fn deref(&self) -> &Book {
            &self.0
        }
    }
    fn run(it: &mut Interp<'_>, name: &str) {
        let (m, p) = it.find(name).unwrap();
        it.run(m, p).unwrap();
    }
    #[test]
    fn independent_runs_keep_module_and_static_state_and_object_aliases() {
        let prog = crate::vba::Program::new(&[(
            "Module1".into(),
            r#"
Private count As Long
Private names As Collection
Private alias As Collection
Private target As Range
Private data() As Long
Sub Init()
 Set names = New Collection
 Set alias = names
 Set target = Range("A1")
 ReDim data(2 To 4)
 data(2) = 7
End Sub
Static Sub Tick()
 Dim own As Long
 Static local As Long
 Dim scratch As Long
 count = count + 1
 own = own + 10
 local = local + 100
 scratch = scratch + 1000
 names.Add count
 target.Value = count + own + local + scratch + data(2) + alias.Count
End Sub
Sub Plain()
 Dim scratch As Long
 scratch = scratch + 1
 Range("B1").Value = scratch
End Sub
"#
            .into(),
        )]);
        let mut host = TestHost::default();
        let state = {
            let mut it = Interp::new(&prog, &mut host);
            run(&mut it, "Module1.Init");
            run(&mut it, "Module1.Tick");
            it.export_state().unwrap()
        };
        {
            let mut it = Interp::new(&prog, &mut host);
            it.import_state(&state).unwrap();
            run(&mut it, "Module1.Tick");
            run(&mut it, "Module1.Plain");
            run(&mut it, "Module1.Plain");
        }
        assert_eq!(host.get("Sheet1", "A1"), json!(2231));
        assert_eq!(host.get("Sheet1", "B1"), json!(1));
    }
    #[test]
    fn checkpoint_retains_null_empty_date_and_array_bounds() {
        let prog =
            crate::vba::Program::new(&[("M".into(), "Dim a As Variant\nDim b As Variant\nDim c As Date\nSub Init()\na=Null\nc=CDate(23)\nEnd Sub".into())]);
        let mut host = TestHost::default();
        let mut it = Interp::new(&prog, &mut host);
        run(&mut it, "M.Init");
        let state = it.export_state().unwrap();
        let mut host2 = TestHost::default();
        let mut restored = Interp::new(&prog, &mut host2);
        restored.import_state(&state).unwrap();
        assert_eq!(restored.export_state().unwrap(), state);
    }
    #[test]
    fn malformed_and_cyclic_checkpoints_fail_without_partial_restore() {
        let prog =
            crate::vba::Program::new(&[("M".into(), "Dim n As Long\nDim c As Collection\nSub Cycle()\nSet c = New Collection\nc.Add c\nEnd Sub".into())]);
        let mut host = TestHost::default();
        let mut it = Interp::new(&prog, &mut host);
        let before = it.export_state().unwrap();
        for bounds in [json!([[i64::MIN, i64::MAX]]), json!([[0, 50001]]), json!([[0, 0]])] {
            let mut bad = before.clone();
            bad["nodes"] = json!([["array", bounds, []]]);
            assert!(it.import_state(&bad).is_err());
            assert_eq!(it.export_state().unwrap(), before);
        }
        let mut bad = before.clone();
        bad["nodes"] = json!([["collection", [[null, ["ref", 0]]]]]);
        assert!(it.import_state(&bad).is_err());
        run(&mut it, "M.Cycle");
        assert!(it.export_state().unwrap_err().contains("Cyclic"));
        // Break the deliberate cycle so the test does not leave a reference-counted allocation.
        if let Some(s) = it.globals.first().and_then(|g| g.get("c"))
            && let Value::Object(Obj::Collection(c)) = &s.borrow().value
        {
            c.borrow_mut().clear();
        }
    }
    #[test]
    fn workbook_scopes_roundtrip_and_malformed_scopes_restore_atomically() {
        let prog = crate::vba::Program::new(&[("M".into(), "Private target As Object\nSub Main()\nEnd Sub".into())]);
        let mut host = TestHost::default();
        let mut it = Interp::new(&prog, &mut host);
        let before = it.export_state().unwrap();
        let mut good = before.clone();
        good["books"] = json!([{"uid":"42","sheets":["Data"],"findState":null}]);
        good["globals"][0][2][2] = json!(["inworkbook", "42", ["worksheet", 0]]);
        it.import_state(&good).unwrap();
        assert_eq!(it.export_state().unwrap(), good);
        for value in [
            json!(["inworkbook", "0", ["worksheet", 0]]),
            json!(["inworkbook", "99", ["worksheet", 0]]),
            json!(["inworkbook", "42", ["worksheet", 1]]),
            json!(["inworkbook", "42", ["inworkbook", "42", ["worksheet", 0]]]),
            json!(["inworkbook", "42", ["application"]]),
        ] {
            let mut invalid = good.clone();
            invalid["globals"][0][2][2] = value;
            assert!(it.import_state(&invalid).is_err());
            assert_eq!(it.export_state().unwrap(), good);
        }
        let mut duplicate = good.clone();
        duplicate["books"] = json!([{"uid":"42","sheets":["Data"]},{"uid":"42","sheets":["Other"]}]);
        assert!(it.import_state(&duplicate).is_err());
        assert_eq!(it.export_state().unwrap(), good);
        let mut legacy = good.clone();
        legacy["version"] = json!(20);
        assert!(it.import_state(&legacy).is_err());
        legacy = before;
        legacy["version"] = json!(20);
        it.import_state(&legacy).unwrap();
    }
}
