//! Geometric worksheet shapes. Public API: learn.microsoft.com/office/vba/api/excel.shapes.
use super::{
    Args, Excel, Host, Json, R, Value, VbaError, XlObj, json,
    operations::{bind, put},
    to_value,
};
use crate::vba::value::Obj;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShapePart {
    Shape,
    Fill,
    Line,
    FillColor,
    LineColor,
    TextFrame,
    Characters,
}
impl ShapePart {
    pub fn name(self) -> &'static str {
        match self {
            Self::Shape => "Shape",
            Self::Fill => "FillFormat",
            Self::Line => "LineFormat",
            Self::FillColor | Self::LineColor => "ColorFormat",
            Self::TextFrame => "TextFrame",
            Self::Characters => "Characters",
        }
    }
    pub fn tag(self) -> &'static str {
        match self {
            Self::Shape => "shape",
            Self::Fill => "fill",
            Self::Line => "line",
            Self::FillColor => "fillColor",
            Self::LineColor => "lineColor",
            Self::TextFrame => "textFrame",
            Self::Characters => "characters",
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "shape" => Self::Shape,
            "fill" => Self::Fill,
            "line" => Self::Line,
            "fillColor" => Self::FillColor,
            "lineColor" => Self::LineColor,
            "textFrame" => Self::TextFrame,
            "characters" => Self::Characters,
            _ => return None,
        })
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ShapeRef {
    pub sheet: usize,
    pub uid: u64,
    pub part: ShapePart,
}
fn object(o: XlObj) -> Value {
    Value::Object(Obj::Xl(o))
}
fn bad() -> VbaError {
    VbaError::new(1004)
}
fn shape(sheet: usize, v: &Json) -> R<Value> {
    let uid = v.get("uid").and_then(Json::as_str).and_then(|v| v.parse::<u64>().ok()).filter(|n| *n > 0).ok_or_else(bad)?;
    Ok(object(XlObj::Shape(ShapeRef { sheet, uid, part: ShapePart::Shape })))
}
impl Excel {
    fn shapes_call(&mut self, host: &mut dyn Host, sheet: usize, op: &str, mut q: Json) -> R<Json> {
        self.flush(host)?;
        put(&mut q, "op", json!(op))?;
        let out = self.call_host(host, self.sheet_path(sheet), "shapes", vec![q])?;
        if !matches!(op, "list" | "get") {
            self.forget();
            self.wrote = true;
        }
        Ok(out)
    }
    pub(super) fn shapes_items(&mut self, host: &mut dyn Host, sheet: usize) -> R<Vec<Value>> {
        self.shapes_call(host, sheet, "list", json!({}))?.as_array().ok_or_else(bad)?.iter().map(|v| shape(sheet, v)).collect()
    }
    pub(super) fn shapes_member(&mut self, host: &mut dyn Host, sheet: usize, p: &str, args: Args, named: &[(String, Value)]) -> R<Value> {
        if matches!(p, "addshape" | "addtextbox") {
            let keys = if p == "addshape" { ["type", "left", "top", "width", "height"] } else { ["orientation", "left", "top", "width", "height"] };
            let a = bind(args, named, &keys, 5)?;
            let kind = a.first().ok_or_else(bad)?.to_i32()?;
            if p == "addtextbox" && kind != 1 {
                return Err(bad());
            }
            let bounds = a.iter().skip(1).map(Value::to_f64).collect::<R<Vec<_>>>()?;
            let v = self.shapes_call(host, sheet, "add", json!({"kind":if p=="addtextbox"{-1}else{kind},"bounds":bounds}))?;
            return shape(sheet, &v);
        }
        let a = bind(args, named, if p == "item" { &["index"] } else { &[] }, usize::from(p == "item"))?;
        match p {
            "application" => Ok(object(XlObj::Application)),
            "parent" => Ok(object(XlObj::Worksheet(sheet))),
            "count" | "item" => {
                let data = self.shapes_call(host, sheet, "list", json!({}))?;
                let list = data.as_array().ok_or_else(bad)?;
                if p == "count" {
                    return Ok(Value::Long(list.len() as i32));
                }
                let key = a.first().ok_or_else(bad)?;
                let v = match key {
                    Value::Str(n) => list.iter().find(|v| v.get("name").and_then(Json::as_str).is_some_and(|v| v.eq_ignore_ascii_case(n))),
                    v => v.to_i32()?.checked_sub(1).and_then(|v| usize::try_from(v).ok()).and_then(|i| list.get(i)),
                }
                .ok_or_else(bad)?;
                shape(sheet, v)
            }
            _ => Err(VbaError::new(438)),
        }
    }
    pub(super) fn shape_member(&mut self, host: &mut dyn Host, c: ShapeRef, p: &str, args: Args, named: &[(String, Value)]) -> R<Value> {
        bind(args, named, &[], 0)?;
        let meta = self.shapes_call(host, c.sheet, "get", json!({"uid":c.uid.to_string()}))?;
        if c.part == ShapePart::Shape && matches!(p, "fill" | "line" | "textframe") && meta.get("editable").and_then(Json::as_bool) != Some(true) {
            return Err(VbaError::new(438));
        }
        let child = |part| Ok(object(XlObj::Shape(ShapeRef { part, ..c })));
        match (c.part, p) {
            (_, "application") => Ok(object(XlObj::Application)),
            (ShapePart::Shape, "parent") => Ok(object(XlObj::Worksheet(c.sheet))),
            (ShapePart::FillColor, "parent") => child(ShapePart::Fill),
            (ShapePart::LineColor, "parent") => child(ShapePart::Line),
            (ShapePart::Characters, "parent") => child(ShapePart::TextFrame),
            (_, "parent") => child(ShapePart::Shape),
            (ShapePart::Shape, "fill") => child(ShapePart::Fill),
            (ShapePart::Shape, "line") => child(ShapePart::Line),
            (ShapePart::Shape, "textframe") => child(ShapePart::TextFrame),
            (ShapePart::TextFrame, "characters") => child(ShapePart::Characters),
            (ShapePart::Fill, "forecolor") => child(ShapePart::FillColor),
            (ShapePart::Line, "forecolor") => child(ShapePart::LineColor),
            (ShapePart::Shape, "delete") => {
                self.shapes_call(host, c.sheet, "delete", json!({"uid":c.uid.to_string()}))?;
                Ok(Value::Empty)
            }
            _ => {
                let key = shape_key(c.part, p).ok_or_else(|| VbaError::new(438))?;
                let v = meta.get(key).ok_or_else(bad)?;
                if matches!(p, "visible") {
                    Ok(Value::Long(if v.as_bool() == Some(true) { -1 } else { 0 }))
                } else if matches!(p, "id" | "rgb") {
                    Ok(Value::Long(v.as_i64().and_then(|n| i32::try_from(n).ok()).ok_or_else(bad)?))
                } else {
                    Ok(to_value(v))
                }
            }
        }
    }
    pub(super) fn shape_assign(&mut self, host: &mut dyn Host, c: ShapeRef, p: &str, args: Args, v: &Value) -> R<()> {
        if !args.is_empty() {
            return Err(VbaError::new(450));
        }
        let key = shape_key(c.part, p).filter(|k| !matches!(*k, "id" | "name")).ok_or_else(|| VbaError::new(438))?;
        let value = if key == "text" {
            json!(v.to_str()?)
        } else if matches!(key, "fill" | "line" | "fillvisible" | "linevisible") {
            json!(v.to_i32()?)
        } else {
            json!(v.to_f64()?)
        };
        self.shapes_call(host, c.sheet, "set", json!({"uid":c.uid.to_string(),"property":key,"value":value}))?;
        Ok(())
    }
}
fn shape_key(part: ShapePart, p: &str) -> Option<&str> {
    Some(match (part, p) {
        (ShapePart::Shape, "id" | "name" | "left" | "top" | "width" | "height" | "rotation") => p,
        (ShapePart::Characters, "text") => "text",
        (ShapePart::FillColor, "rgb") => "fill",
        (ShapePart::LineColor, "rgb") => "line",
        (ShapePart::Fill, "visible") => "fillvisible",
        (ShapePart::Line, "visible") => "linevisible",
        (ShapePart::Line, "weight") => "weight",
        _ => return None,
    })
}
