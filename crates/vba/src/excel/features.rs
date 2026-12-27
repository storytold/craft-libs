//! Classic notes, cell links and validation. Keep references in the owning sheet,
//! refreshing metadata from the host on access so edits and rollbacks stay visible.
use super::{
    Args, Excel, Host, Json, R, Value, VbaError, XlObj, XlRange, json,
    operations::{bind, put},
    parse_cell, to_value,
};
use crate::vba::value::Obj;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Feature {
    Comment,
    Comments,
    Hyperlink,
    Hyperlinks,
    Validation,
    FormatConditions,
}
use Feature::*;
impl Feature {
    pub fn name(self) -> &'static str {
        match self {
            Comment => "Comment",
            Comments => "Comments",
            Hyperlink => "Hyperlink",
            Hyperlinks => "Hyperlinks",
            Validation => "Validation",
            FormatConditions => "FormatConditions",
        }
    }
    pub(crate) fn parse(name: &str) -> Option<Self> {
        [Comment, Comments, Hyperlink, Hyperlinks, Validation, FormatConditions].into_iter().find(|k| k.name() == name)
    }
}
fn obj(x: XlObj) -> Value {
    Value::Object(Obj::Xl(x))
}
fn invalid() -> VbaError {
    VbaError::new(1004)
}
fn supplied(a: &[Value], n: usize) -> Option<&Value> {
    a.get(n).filter(|x| !matches!(x, Value::Missing))
}
fn one(r: XlRange) -> XlRange {
    XlRange { r2: r.r1, c2: r.c1, ..r }
}

impl Excel {
    fn feature_call(&mut self, host: &mut dyn Host, r: XlRange, op: &str, mut p: Json) -> R<Json> {
        self.flush(host)?;
        put(&mut p, "op", json!(op))?;
        put(&mut p, "range", json!(r.a1()))?;
        let value = self.call_host(host, self.sheet_path(r.sheet), "cellFeatures", vec![p])?;
        if !matches!(op, "comment" | "comments" | "hyperlink" | "hyperlinks" | "validation") {
            self.cache.clear();
            self.used.clear();
            self.wrote = true;
        }
        Ok(value)
    }
    pub(super) fn cell_member(&mut self, host: &mut dyn Host, r: XlRange, p: &str, args: Args, named: &[(String, Value)]) -> R<Value> {
        if p == "formatconditions" {
            return if args.is_empty() && named.is_empty() {
                Ok(obj(XlObj::Feature(r, FormatConditions)))
            } else {
                self.conditions_member(host, r, "item", args, named)
            };
        }
        match p {
            "hyperlinks" | "comments" => {
                let k = if p == "hyperlinks" { Hyperlinks } else { Comments };
                if args.is_empty() && named.is_empty() {
                    return Ok(obj(XlObj::Feature(r, k)));
                }
                self.feature_member(host, r, k, "item", args, named)
            }
            "addcomment" => {
                let a = bind(args, named, &["text"], 0)?;
                let text = supplied(&a, 0).map(Value::to_str).transpose()?.unwrap_or_default();
                self.feature_call(host, one(r), "addNote", json!({"text":text}))?;
                Ok(obj(XlObj::Feature(one(r), Comment)))
            }
            _ => {
                bind(args, named, &[], 0)?;
                match p {
                    "comment" => {
                        if self.feature_call(host, one(r), "comment", json!({}))?.is_null() {
                            Ok(Value::Nothing)
                        } else {
                            Ok(obj(XlObj::Feature(one(r), Comment)))
                        }
                    }
                    "validation" => Ok(obj(XlObj::Feature(r, Validation))),
                    "clearcomments" | "clearhyperlinks" => {
                        self.feature_call(host, r, if p == "clearcomments" { "clearNotes" } else { "clearLinks" }, json!({}))?;
                        Ok(Value::Empty)
                    }
                    _ => Err(VbaError::new(438)),
                }
            }
        }
    }
    pub(super) fn feature_items(&mut self, host: &mut dyn Host, r: XlRange, k: Feature) -> R<Vec<Value>> {
        if k == FormatConditions {
            return self.condition_items(host, r);
        }
        let (op, child) = match k {
            Comments => ("comments", Comment),
            Hyperlinks => ("hyperlinks", Hyperlink),
            _ => return Err(VbaError::new(438)),
        };
        let list = self.feature_call(host, r, op, json!({}))?;
        list.as_array()
            .ok_or_else(invalid)?
            .iter()
            .map(|cell| {
                let (r1, c1) = cell.as_str().and_then(parse_cell).ok_or_else(invalid)?;
                Ok(obj(XlObj::Feature(XlRange { sheet: r.sheet, r1, c1, r2: r1, c2: c1 }, child)))
            })
            .collect()
    }
    pub(super) fn feature_member(&mut self, host: &mut dyn Host, r: XlRange, k: Feature, p: &str, args: Args, named: &[(String, Value)]) -> R<Value> {
        if k == FormatConditions {
            return self.conditions_member(host, r, p, args, named);
        }
        match (k, p) {
            (Comments | Hyperlinks, "count" | "item") => {
                let a = bind(args, named, if p == "count" { &[] } else { &["index"] }, usize::from(p == "item"))?;
                let list = self.feature_items(host, r, k)?;
                if p == "count" {
                    return Ok(Value::Long(list.len() as i32));
                }
                let i = a.first().ok_or_else(invalid)?.to_i32()?;
                let index = usize::try_from(i).ok().and_then(|n| n.checked_sub(1)).ok_or_else(invalid)?;
                list.get(index).cloned().ok_or_else(invalid)
            }
            (Hyperlinks, "add") => {
                let a = bind(args, named, &["anchor", "address", "subaddress", "screentip", "texttodisplay"], 2)?;
                let Some(Value::Object(Obj::Xl(XlObj::Range(anchor)))) = a.first() else {
                    return Err(VbaError::new(13));
                };
                if anchor.sheet != r.sheet || anchor.r1 < r.r1 || anchor.c1 < r.c1 || anchor.r1 > r.r2 || anchor.c1 > r.c2 {
                    return Err(invalid());
                }
                let mut packet = json!({"address":"","subaddress":"","screentip":""});
                for (i, key) in ["address", "subaddress", "screentip", "texttodisplay"].iter().enumerate() {
                    if let Some(v) = supplied(&a, i + 1) {
                        put(&mut packet, key, json!(v.to_str()?))?;
                    }
                }
                self.feature_call(host, one(*anchor), "putLink", packet)?;
                Ok(obj(XlObj::Feature(one(*anchor), Hyperlink)))
            }
            (Validation, "add" | "modify") => {
                let keys = ["type", "alertstyle", "operator", "formula1", "formula2"];
                let a = bind(args, named, &keys, usize::from(p == "add"))?;
                let mut packet = if p == "add" { json!({"operator":1,"alertstyle":1}) } else { self.feature_call(host, r, "validation", json!({}))? };
                if packet.is_null() {
                    return Err(invalid());
                }
                for (i, key) in keys.iter().enumerate() {
                    if let Some(value) = supplied(&a, i) {
                        put(&mut packet, key, if i < 3 { json!(value.to_i32()?) } else { json!(value.to_str()?) })?;
                    }
                }
                self.feature_call(host, r, if p == "add" { "addRule" } else { "modifyRule" }, packet)?;
                Ok(Value::Empty)
            }
            (Comment, "text") => {
                let a = bind(args, named, &["text", "start", "overwrite"], 0)?;
                let v = self.feature_call(host, r, "comment", json!({}))?;
                let old = v.get("text").and_then(Json::as_str).ok_or_else(invalid)?;
                let Some(input) = supplied(&a, 0) else {
                    return Ok(Value::str(old));
                };
                let mut text = input.to_str()?;
                if let Some(start) = supplied(&a, 1) {
                    let pos = usize::try_from(start.to_i32()?).ok().and_then(|n| n.checked_sub(1)).filter(|i| *i <= old.chars().count()).ok_or_else(invalid)?;
                    let overwrite = supplied(&a, 2).map(Value::to_bool).transpose()?.unwrap_or(true);
                    let end = if overwrite { pos + text.chars().count() } else { pos };
                    text = format!("{}{}{}", old.chars().take(pos).collect::<String>(), text, old.chars().skip(end).collect::<String>());
                }
                self.feature_call(host, r, "editNote", json!({"text":text}))?;
                Ok(Value::str(text.as_str()))
            }
            _ => {
                bind(args, named, &[], 0)?;
                match (k, p) {
                    (_, "application") => Ok(obj(XlObj::Application)),
                    (Comment, "parent") | (Hyperlink, "range") | (Validation, "parent") => Ok(obj(XlObj::Range(r))),
                    (_, "parent") => Ok(obj(XlObj::Worksheet(r.sheet))),
                    (Comment | Hyperlink | Hyperlinks | Validation, "delete") => {
                        let op = match k {
                            Comment => "clearNotes",
                            Validation => "deleteRule",
                            _ => "clearLinks",
                        };
                        self.feature_call(host, r, op, json!({}))?;
                        Ok(Value::Empty)
                    }
                    (Comment | Hyperlink | Validation, _) => {
                        let v = self.feature_call(host, r, &k.name().to_ascii_lowercase(), json!({}))?;
                        if v.is_null() {
                            return Err(invalid());
                        }
                        let field = v.get(p).ok_or_else(|| VbaError::new(438))?;
                        if let Some(n) = field.as_i64() {
                            return Ok(Value::Long(n as i32));
                        }
                        Ok(to_value(field))
                    }
                    _ => Err(VbaError::new(438)),
                }
            }
        }
    }
    pub(super) fn feature_assign(&mut self, host: &mut dyn Host, r: XlRange, k: Feature, p: &str, args: Args, v: &Value) -> R<()> {
        if !args.is_empty() {
            return Err(VbaError::new(450));
        }
        let (op, mut packet, value) = match (k, p) {
            (Comment, "visible") => ("visible", json!({}), json!(v.to_bool()?)),
            (Comment, "text") => ("editNote", json!({}), json!(v.to_str()?)),
            (Hyperlink, "address" | "subaddress" | "screentip" | "texttodisplay") => {
                let mut link = self.feature_call(host, r, "hyperlink", json!({}))?;
                if p != "texttodisplay"
                    && let Some(data) = link.as_object_mut()
                {
                    data.remove("texttodisplay");
                }
                if matches!(p, "address" | "subaddress") {
                    put(&mut link, if p == "address" { "subaddress" } else { "address" }, json!(""))?;
                }
                ("putLink", link, json!(v.to_str()?))
            }
            (Validation, "ignoreblank" | "incelldropdown" | "showinput" | "showerror") => {
                ("modifyRule", self.feature_call(host, r, "validation", json!({}))?, json!(v.to_bool()?))
            }
            (Validation, "inputtitle" | "inputmessage" | "errortitle" | "errormessage") => {
                ("modifyRule", self.feature_call(host, r, "validation", json!({}))?, json!(v.to_str()?))
            }
            _ => return Err(VbaError::new(438)),
        };
        if packet.is_null() {
            return Err(invalid());
        }
        put(&mut packet, p, value)?;
        self.feature_call(host, r, op, packet)?;
        Ok(())
    }
}
