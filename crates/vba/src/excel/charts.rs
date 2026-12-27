//! Embedded charts use native model identities, including individual series.
use super::{
    Args, Array, Excel, Host, Json, R, Rc, Value, VbaError, XlObj, json,
    operations::{bind, put},
    to_json, to_value,
};
use crate::vba::value::Obj;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChartKindRef {
    Object,
    Chart,
    Title,
    Legend,
    SeriesCollection,
    Series,
}
impl ChartKindRef {
    pub fn tag(self) -> &'static str {
        match self {
            Self::Object => "object",
            Self::Chart => "chart",
            Self::Title => "title",
            Self::Legend => "legend",
            Self::SeriesCollection => "seriescollection",
            Self::Series => "series",
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "object" => Self::Object,
            "chart" => Self::Chart,
            "title" => Self::Title,
            "legend" => Self::Legend,
            "seriescollection" => Self::SeriesCollection,
            "series" => Self::Series,
            _ => return None,
        })
    }
    pub fn type_name(self) -> &'static str {
        match self {
            Self::Object => "ChartObject",
            Self::Chart => "Chart",
            Self::Title => "ChartTitle",
            Self::Legend => "Legend",
            Self::SeriesCollection => "SeriesCollection",
            Self::Series => "Series",
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ChartRef {
    pub sheet: usize,
    pub uid: u64,
    pub kind: ChartKindRef,
    pub series: u64,
}
fn field<'a>(v: &'a Json, key: &str) -> &'a Json {
    v.get(key).unwrap_or(&Json::Null)
}
fn long(v: &Json) -> R<Value> {
    v.as_i64().and_then(|n| i32::try_from(n).ok()).map(Value::Long).ok_or(VbaError::new(1004))
}
fn object(o: XlObj) -> Value {
    Value::Object(Obj::Xl(o))
}
fn id(v: &Json) -> R<u64> {
    v.as_str().and_then(|s| s.parse().ok()).filter(|n| *n > 0).ok_or(VbaError::new(1004))
}
impl Excel {
    fn chart_call(&mut self, host: &mut dyn Host, sheet: usize, p: Json) -> R<Json> {
        self.call_host(host, self.sheet_path(sheet), "charts", vec![p])
    }
    fn chart_packet(c: ChartRef, op: &str) -> Json {
        json!({"op":op,"uid":c.uid.to_string(),"series":c.series.to_string(),"kind":c.kind.tag()})
    }
    fn chart_value(sheet: usize, v: &Json, kind: ChartKindRef) -> R<Value> {
        Ok(object(XlObj::Chart(ChartRef { sheet, uid: id(field(v, "uid"))?, kind, series: 0 })))
    }
    pub(super) fn chart_objects(&mut self, host: &mut dyn Host, sheet: usize, args: Args, named: &[(String, Value)]) -> R<Value> {
        if args.is_empty() && named.is_empty() { Ok(object(XlObj::ChartObjects(sheet))) } else { self.chart_objects_member(host, sheet, "item", args, named) }
    }
    pub(super) fn chart_objects_member(&mut self, host: &mut dyn Host, sheet: usize, p: &str, args: Args, named: &[(String, Value)]) -> R<Value> {
        if p == "add" {
            let a = bind(args, named, &["Left", "Top", "Width", "Height"], 4)?;
            let coords = a.iter().map(Value::to_f64).collect::<R<Vec<_>>>()?;
            let out = self.chart_call(host, sheet, json!({"op":"add","bounds":coords}))?;
            self.forget();
            return Self::chart_value(sheet, &out, ChartKindRef::Object);
        }
        if matches!(p, "application" | "parent") {
            bind(args, named, &[], 0)?;
            return Ok(object(if p == "parent" { XlObj::Worksheet(sheet) } else { XlObj::Application }));
        }
        let a = bind(args, named, if p == "item" { &["Index"] } else { &[] }, usize::from(p == "item"))?;
        if p == "delete" {
            self.chart_call(host, sheet, json!({"op":"deleteAll"}))?;
            self.forget();
            return Ok(Value::Empty);
        }
        if !matches!(p, "item" | "count") {
            return Err(VbaError::new(438));
        }
        let data = self.chart_call(host, sheet, json!({"op":"list"}))?;
        let list = data.as_array().ok_or(VbaError::new(1004))?;
        if p == "count" {
            return Ok(Value::Long(list.len() as i32));
        }
        let key = a.first().ok_or(VbaError::new(449))?;
        let v = match key {
            Value::Str(n) => list.iter().find(|v| field(v, "name").as_str().is_some_and(|s| s.eq_ignore_ascii_case(n))),
            v => v.to_i64()?.checked_sub(1).and_then(|n| usize::try_from(n).ok()).and_then(|n| list.get(n)),
        }
        .ok_or(VbaError::new(9))?;
        Self::chart_value(sheet, v, ChartKindRef::Object)
    }
    pub(super) fn chart_member(&mut self, host: &mut dyn Host, c: ChartRef, p: &str, args: Args, named: &[(String, Value)]) -> R<Value> {
        if p == "setsourcedata" && c.kind == ChartKindRef::Chart {
            let a = bind(args, named, &["Source", "PlotBy"], 1)?;
            let source = match a.first() {
                Some(Value::Object(Obj::Xl(XlObj::Range(r)))) => self.range_path(r),
                _ => return Err(VbaError::new(13)),
            };
            let plot = a.get(1).filter(|v| !matches!(v, Value::Missing)).map(Value::to_i32).transpose()?.unwrap_or(2);
            let mut q = Self::chart_packet(c, "source");
            put(&mut q, "source", source)?;
            put(&mut q, "plotBy", json!(plot))?;
            self.chart_call(host, c.sheet, q)?;
            self.forget();
            return Ok(Value::Empty);
        }
        let a = bind(args, named, if p == "item" || p == "seriescollection" { &["Index"] } else { &[] }, usize::from(p == "item"))?;
        let info = self.chart_call(host, c.sheet, Self::chart_packet(c, "get"))?;
        if p == "application" {
            return Ok(object(XlObj::Application));
        }
        if p == "parent" {
            return Ok(object(match c.kind {
                ChartKindRef::Object => XlObj::Worksheet(c.sheet),
                ChartKindRef::Chart => XlObj::Chart(ChartRef { kind: ChartKindRef::Object, ..c }),
                _ => XlObj::Chart(ChartRef { kind: ChartKindRef::Chart, series: 0, ..c }),
            }));
        }
        if p == "delete" && !matches!(c.kind, ChartKindRef::SeriesCollection) {
            self.chart_call(host, c.sheet, Self::chart_packet(c, "delete"))?;
            self.forget();
            return Ok(Value::Empty);
        }
        match c.kind {
            ChartKindRef::Object => match p {
                "chart" => Ok(object(XlObj::Chart(ChartRef { kind: ChartKindRef::Chart, ..c }))),
                "name" | "left" | "top" | "width" | "height" => Ok(to_value(field(&info, p))),
                "index" => long(field(&info, p)),
                "topleftcell" | "bottomrightcell" => self.range_result(field(&info, p)),
                _ => Err(VbaError::new(438)),
            },
            ChartKindRef::Chart => match p {
                "charttype" | "hastitle" | "haslegend" | "plotby" => {
                    if p == "charttype" && field(&info, p).is_null() {
                        return Err(VbaError::new(1004));
                    }
                    if matches!(p, "charttype" | "plotby") { long(field(&info, p)) } else { Ok(to_value(field(&info, p))) }
                }
                "charttitle" | "legend" => {
                    if field(&info, if p == "legend" { "haslegend" } else { "hastitle" }) != &json!(true) {
                        return Err(VbaError::new(1004));
                    }
                    Ok(object(XlObj::Chart(ChartRef { kind: if p == "legend" { ChartKindRef::Legend } else { ChartKindRef::Title }, ..c })))
                }
                "seriescollection" => {
                    let collection = ChartRef { kind: ChartKindRef::SeriesCollection, ..c };
                    if a.first().is_some_and(|v| !matches!(v, Value::Missing)) {
                        self.chart_member(host, collection, "item", a.get(..1).ok_or(VbaError::new(449))?, &[])
                    } else {
                        Ok(object(XlObj::Chart(collection)))
                    }
                }
                _ => Err(VbaError::new(438)),
            },
            ChartKindRef::Title if matches!(p, "text" | "caption") => {
                if field(&info, "hastitle") == &json!(true) {
                    Ok(to_value(field(&info, "title")))
                } else {
                    Err(VbaError::new(1004))
                }
            }
            ChartKindRef::Legend if p == "position" => {
                if field(&info, "haslegend") == &json!(true) {
                    long(field(&info, "legend"))
                } else {
                    Err(VbaError::new(1004))
                }
            }
            ChartKindRef::SeriesCollection => {
                if p == "newseries" {
                    let out = self.chart_call(host, c.sheet, Self::chart_packet(c, "newSeries"))?;
                    self.forget();
                    return Ok(object(XlObj::Chart(ChartRef { kind: ChartKindRef::Series, series: id(field(&out, "seriesUid"))?, ..c })));
                }
                let list = field(&info, "series").as_array().ok_or(VbaError::new(1004))?;
                if p == "count" {
                    return Ok(Value::Long(list.len() as i32));
                }
                if p != "item" {
                    return Err(VbaError::new(438));
                }
                let key = a.first().ok_or(VbaError::new(449))?;
                let v = match key {
                    Value::Str(n) => list.iter().find(|v| field(v, "name").as_str().is_some_and(|s| s.eq_ignore_ascii_case(n))),
                    v => v.to_i64()?.checked_sub(1).and_then(|n| usize::try_from(n).ok()).and_then(|n| list.get(n)),
                }
                .ok_or(VbaError::new(9))?;
                Ok(object(XlObj::Chart(ChartRef { kind: ChartKindRef::Series, series: id(field(v, "uid"))?, ..c })))
            }
            ChartKindRef::Series => {
                let series = field(&info, "series")
                    .as_array()
                    .and_then(|a| a.iter().find(|s| field(s, "uid").as_str().and_then(|s| s.parse::<u64>().ok()) == Some(c.series)))
                    .ok_or(VbaError::new(1004))?;
                if matches!(p, "name" | "index" | "charttype" | "axisgroup") {
                    return if p == "name" { Ok(to_value(field(series, p))) } else { long(field(series, p)) };
                }
                if matches!(p, "values" | "xvalues") {
                    let mut packet = Self::chart_packet(c, "values");
                    put(&mut packet, "property", json!(p))?;
                    let out = self.chart_call(host, c.sheet, packet)?;
                    let list = out.as_array().filter(|a| a.len() <= 100_000).ok_or(VbaError::new(1004))?;
                    let mut array = Array::new(vec![(1, list.len() as i64)])?;
                    array.data = list.iter().map(to_value).collect();
                    return Ok(Value::Array(Rc::new(std::cell::RefCell::new(array))));
                }
                Err(VbaError::new(438))
            }
            _ => Err(VbaError::new(438)),
        }
    }
    pub(super) fn assign_chart(&mut self, host: &mut dyn Host, c: ChartRef, p: &str, args: Args, v: &Value) -> R<()> {
        if !args.is_empty() {
            return Err(VbaError::new(450));
        }
        let mut q = Self::chart_packet(c, "set");
        put(&mut q, "property", json!(p))?;
        let encoded = if c.kind == ChartKindRef::Series && matches!(p, "values" | "xvalues") {
            match v {
                Value::Object(Obj::Xl(XlObj::Range(r))) => json!({"range":self.range_path(r)}),
                Value::Array(a) => {
                    let a = a.borrow();
                    if a.data.len() > 100_000 || a.bounds.len() > 2 || a.bounds.len() == 2 && a.bounds.iter().all(|(lo, hi)| lo != hi) {
                        return Err(VbaError::new(1004));
                    }
                    json!({"items":a.data.iter().map(to_json).collect::<R<Vec<_>>>()?})
                }
                _ => return Err(VbaError::new(13)),
            }
        } else if matches!(p, "hastitle" | "haslegend") {
            json!(v.to_bool()?)
        } else if matches!(p, "name" | "text" | "caption") {
            json!(v.to_str()?)
        } else {
            json!(v.to_f64()?)
        };
        put(&mut q, "value", encoded)?;
        self.chart_call(host, c.sheet, q)?;
        self.forget();
        Ok(())
    }
    pub(super) fn chart_items(&mut self, host: &mut dyn Host, o: &XlObj) -> R<Vec<Value>> {
        let list = match o {
            XlObj::ChartObjects(sheet) => {
                let data = self.chart_call(host, *sheet, json!({"op":"list"}))?;
                return data.as_array().ok_or(VbaError::new(1004))?.iter().map(|v| Self::chart_value(*sheet, v, ChartKindRef::Object)).collect();
            }
            XlObj::Chart(c) if c.kind == ChartKindRef::SeriesCollection => {
                let data = self.chart_call(host, c.sheet, Self::chart_packet(*c, "get"))?;
                field(&data, "series")
                    .as_array()
                    .ok_or(VbaError::new(1004))?
                    .iter()
                    .map(|v| Ok(object(XlObj::Chart(ChartRef { kind: ChartKindRef::Series, series: id(field(v, "uid"))?, ..*c }))))
                    .collect::<R<Vec<_>>>()?
            }
            _ => return Err(VbaError::new(438)),
        };
        Ok(list)
    }
}
