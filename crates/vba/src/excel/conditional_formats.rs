//! Conditional formats refer to a native rule identity, never a mutable collection index.
use super::{
    Args, Excel, Host, Json, R, Rc, Value, VbaError, XlObj, XlRange,
    features::Feature,
    json,
    operations::{bind, put},
    parse_a1, to_value,
};
use crate::vba::value::Obj;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConditionPart {
    Condition,
    Top10,
    AboveAverage,
    UniqueValues,
    ColorScale,
    DataBar,
    IconSet,
    Font,
    Interior,
    Borders,
    Border(u8),
    ScaleCriteria,
    ScaleCriterion(u8),
    ScaleColor(u8),
    BarColor,
    MinPoint,
    MaxPoint,
    IconCriteria,
    IconCriterion(u8),
}
impl ConditionPart {
    pub fn is_rule(self) -> bool {
        matches!(self, Self::Condition | Self::Top10 | Self::AboveAverage | Self::UniqueValues | Self::ColorScale | Self::DataBar | Self::IconSet)
    }
    pub fn name(self) -> &'static str {
        match self {
            Self::Condition => "FormatCondition",
            Self::Top10 => "Top10",
            Self::AboveAverage => "AboveAverage",
            Self::UniqueValues => "UniqueValues",
            Self::ColorScale => "ColorScale",
            Self::DataBar => "Databar",
            Self::IconSet => "IconSetCondition",
            Self::Font => "Font",
            Self::Interior => "Interior",
            Self::Borders => "Borders",
            Self::Border(_) => "Border",
            Self::ScaleCriteria => "ColorScaleCriteria",
            Self::ScaleCriterion(_) => "ColorScaleCriterion",
            Self::ScaleColor(_) | Self::BarColor => "FormatColor",
            Self::MinPoint | Self::MaxPoint => "ConditionValue",
            Self::IconCriteria => "IconCriteria",
            Self::IconCriterion(_) => "IconCriterion",
        }
    }
    pub fn tag(self) -> String {
        match self {
            Self::Border(i) => format!("border:{i}"),
            Self::ScaleCriterion(i) => format!("criterion:{i}"),
            Self::ScaleColor(i) => format!("scaleColor:{i}"),
            Self::IconCriterion(i) => format!("icon:{i}"),
            _ => match self {
                Self::Condition => "condition",
                Self::Top10 => "top10",
                Self::AboveAverage => "aboveAverage",
                Self::UniqueValues => "uniqueValues",
                Self::ColorScale => "colorScale",
                Self::DataBar => "dataBar",
                Self::IconSet => "iconSet",
                Self::Font => "font",
                Self::Interior => "interior",
                Self::Borders => "borders",
                Self::ScaleCriteria => "criteria",
                Self::BarColor => "barColor",
                Self::MinPoint => "minPoint",
                Self::MaxPoint => "maxPoint",
                Self::IconCriteria => "iconCriteria",
                _ => "invalid",
            }
            .to_string(),
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "condition" => Self::Condition,
            "top10" => Self::Top10,
            "aboveAverage" => Self::AboveAverage,
            "uniqueValues" => Self::UniqueValues,
            "colorScale" => Self::ColorScale,
            "dataBar" => Self::DataBar,
            "iconSet" => Self::IconSet,
            "font" => Self::Font,
            "interior" => Self::Interior,
            "borders" => Self::Borders,
            "criteria" => Self::ScaleCriteria,
            "barColor" => Self::BarColor,
            "minPoint" => Self::MinPoint,
            "maxPoint" => Self::MaxPoint,
            "iconCriteria" => Self::IconCriteria,
            _ => {
                let (prefix, n) = s.split_once(':')?;
                let n: u8 = n.parse().ok()?;
                match prefix {
                    "border" if (7..=10).contains(&n) => Self::Border(n),
                    "criterion" if (1..=3).contains(&n) => Self::ScaleCriterion(n),
                    "scaleColor" if (1..=3).contains(&n) => Self::ScaleColor(n),
                    "icon" if (1..=5).contains(&n) => Self::IconCriterion(n),
                    _ => return None,
                }
            }
        })
    }
    fn rule(kind: i64) -> Self {
        match kind {
            3 => Self::ColorScale,
            4 => Self::DataBar,
            5 => Self::Top10,
            6 => Self::IconSet,
            8 => Self::UniqueValues,
            12 => Self::AboveAverage,
            _ => Self::Condition,
        }
    }
}
#[derive(Clone, Copy, Debug, Eq)]
pub struct ConditionRef {
    pub range: XlRange,
    pub uid: u64,
    pub part: ConditionPart,
}
impl PartialEq for ConditionRef {
    fn eq(&self, other: &Self) -> bool {
        self.range.sheet == other.range.sheet && self.uid == other.uid && (self.part == other.part || (self.part.is_rule() && other.part.is_rule()))
    }
}
fn invalid() -> VbaError {
    VbaError::new(1004)
}
fn object(o: XlObj) -> Value {
    Value::Object(Obj::Xl(o))
}
fn supplied(a: &[Value], i: usize) -> Option<&Value> {
    a.get(i).filter(|v| !matches!(v, Value::Missing))
}
fn condition(r: XlRange, v: &Json) -> R<Value> {
    let uid = v.get("uid").unwrap_or(v).as_str().and_then(|s| s.parse::<u64>().ok()).filter(|n| *n > 0).ok_or_else(invalid)?;
    Ok(object(XlObj::FormatCondition(ConditionRef { range: r, uid, part: ConditionPart::rule(v.get("type").and_then(Json::as_i64).unwrap_or(0)) })))
}
/// Numeric arguments travel as JSON numbers, independently of CStr's regional formatting.
fn formula(v: &Value) -> R<Json> {
    match v {
        Value::Str(_) => Ok(json!(v.to_str()?)),
        _ => {
            let n = v.to_f64()?;
            if !n.is_finite() {
                return Err(invalid());
            }
            Ok(json!(n))
        }
    }
}
fn definition(args: Args, named: &[(String, Value)]) -> R<Json> {
    let a = bind(args, named, &["type", "operator", "formula1", "formula2"], 1)?;
    let mut q = json!({});
    let expression = a.first().ok_or_else(invalid)?.to_i32()? == 2;
    for (i, key) in ["type", "operator", "formula1", "formula2"].iter().enumerate() {
        if expression && matches!(i, 1 | 3) {
            continue;
        }
        if i == 3 && supplied(&a, 1).is_some_and(|op| op.to_i32().is_ok_and(|n| !matches!(n, 1 | 2))) {
            continue;
        }
        if let Some(v) = supplied(&a, i) {
            put(&mut q, key, if i < 2 { json!(v.to_i32()?) } else { formula(v)? })?;
        }
    }
    Ok(q)
}
impl Excel {
    pub(super) fn condition_children(&mut self, host: &mut dyn Host, c: ConditionRef) -> R<Vec<Value>> {
        let indices: Vec<i32> = match c.part {
            ConditionPart::Borders => (7..=10).collect(),
            ConditionPart::ScaleCriteria | ConditionPart::IconCriteria => {
                let count = self.condition_member(host, c, "count", &[], &[])?.to_i32()?;
                (1..=count).collect()
            }
            _ => return Err(VbaError::new(438)),
        };
        indices.into_iter().map(|i| self.condition_member(host, c, "item", &[Value::Long(i)], &[])).collect()
    }

    fn conditions_call(&mut self, host: &mut dyn Host, r: XlRange, op: &str, mut q: Json) -> R<Json> {
        self.flush(host)?;
        put(&mut q, "range", json!(r.a1()))?;
        put(&mut q, "op", json!(op))?;
        let out = self.call_host(host, self.sheet_path(r.sheet), "conditionalFormats", vec![q])?;
        if !matches!(op, "list" | "get") {
            self.forget();
            self.wrote = true;
        }
        Ok(out)
    }
    fn condition_call(&mut self, host: &mut dyn Host, c: ConditionRef, op: &str, mut q: Json) -> R<Json> {
        put(&mut q, "uid", json!(c.uid.to_string()))?;
        put(&mut q, "part", json!(if c.part.is_rule() { "condition".to_string() } else { c.part.tag() }))?;
        self.conditions_call(host, c.range, op, q)
    }
    pub(super) fn condition_items(&mut self, host: &mut dyn Host, r: XlRange) -> R<Vec<Value>> {
        self.conditions_call(host, r, "list", json!({}))?.as_array().ok_or_else(invalid)?.iter().map(|id| condition(r, id)).collect()
    }
    pub(super) fn conditions_member(&mut self, host: &mut dyn Host, r: XlRange, p: &str, args: Args, named: &[(String, Value)]) -> R<Value> {
        if matches!(p, "add" | "addtop10" | "addaboveaverage" | "adduniquevalues" | "addcolorscale" | "adddatabar" | "addiconsetcondition") {
            let q = if p == "add" {
                definition(args, named)?
            } else {
                let a = bind(args, named, if p == "addcolorscale" { &["colorscaletype"] } else { &[] }, usize::from(p == "addcolorscale"))?;
                json!({"advanced":p,"colors":a.first().map(Value::to_i32).transpose()?})
            };
            let id = self.conditions_call(host, r, "add", q)?;
            return condition(r, &id);
        }
        let a = bind(args, named, if p == "item" { &["index"] } else { &[] }, usize::from(p == "item"))?;
        match p {
            "application" => Ok(object(XlObj::Application)),
            "parent" => Ok(object(XlObj::Range(r))),
            "delete" => {
                self.conditions_call(host, r, "deleteAll", json!({}))?;
                Ok(Value::Empty)
            }
            "count" | "item" => {
                let items = self.condition_items(host, r)?;
                if p == "count" {
                    return Ok(Value::Long(items.len() as i32));
                }
                let n = a.first().ok_or_else(invalid)?.to_i32()?;
                usize::try_from(n).ok().and_then(|n| n.checked_sub(1)).and_then(|n| items.get(n)).cloned().ok_or_else(invalid)
            }
            _ => Err(VbaError::new(438)),
        }
    }
    pub(super) fn condition_member(&mut self, host: &mut dyn Host, c: ConditionRef, p: &str, args: Args, named: &[(String, Value)]) -> R<Value> {
        if c.part.is_rule() {
            if p == "modify" {
                let q = definition(args, named)?;
                self.condition_call(host, c, "modify", q)?;
                return Ok(Value::Empty);
            }
            if p == "modifyappliestorange" {
                let a = bind(args, named, &["range"], 1)?;
                let Some(Value::Object(Obj::Xl(XlObj::Range(r)))) = a.first() else {
                    return Err(VbaError::new(13));
                };
                if r.sheet != c.range.sheet {
                    return Err(invalid());
                }
                self.condition_call(host, c, "appliesTo", json!({"appliesTo":r.a1()}))?;
                return Ok(Value::Empty);
            }
        }
        if matches!(c.part, ConditionPart::MinPoint | ConditionPart::MaxPoint) && p == "modify" {
            let a = bind(args, named, &["newtype", "newvalue"], 1)?;
            let mut q = json!({"type":a.first().ok_or_else(invalid)?.to_i32()?});
            if let Some(v) = supplied(&a, 1) {
                put(&mut q, "value", formula(v)?)?;
            }
            self.condition_call(host, c, "threshold", q)?;
            return Ok(Value::Empty);
        }
        if matches!(c.part, ConditionPart::Borders | ConditionPart::ScaleCriteria | ConditionPart::IconCriteria) && p == "item" {
            let a = bind(args, named, &["index"], 1)?;
            let i = a.first().ok_or_else(invalid)?.to_i32()?;
            let meta = self.condition_call(host, c, "get", json!({}))?;
            let part = match c.part {
                ConditionPart::Borders if (7..=10).contains(&i) => ConditionPart::Border(i as u8),
                ConditionPart::ScaleCriteria if i > 0 && i <= meta.get("criteria").and_then(Json::as_array).map_or(0, |a| a.len()) as i32 => {
                    ConditionPart::ScaleCriterion(i as u8)
                }
                ConditionPart::IconCriteria if i > 0 && i <= meta.get("iconCriteria").and_then(Json::as_array).map_or(0, |a| a.len()) as i32 => {
                    ConditionPart::IconCriterion(i as u8)
                }
                _ => return Err(invalid()),
            };
            return Ok(object(XlObj::FormatCondition(ConditionRef { part, ..c })));
        }
        if c.part.is_rule() && matches!(p, "borders" | "colorscalecriteria" | "iconcriteria") {
            let part = match p {
                "borders" => ConditionPart::Borders,
                "colorscalecriteria" => ConditionPart::ScaleCriteria,
                _ => ConditionPart::IconCriteria,
            };
            let child = ConditionRef { part, ..c };
            self.condition_call(host, child, "get", json!({}))?;
            if args.is_empty() && named.is_empty() {
                return Ok(object(XlObj::FormatCondition(child)));
            }
            return self.condition_member(host, child, "item", args, named);
        }
        bind(args, named, &[], 0)?;
        // Validate the identity for every access, including nested formatting objects.
        let meta = self.condition_call(host, c, "get", json!({}))?;
        let root = ConditionPart::rule(meta.get("type").and_then(Json::as_i64).unwrap_or(0));
        let child = |part| Ok(object(XlObj::FormatCondition(ConditionRef { part, ..c })));
        match (c.part, p) {
            (_, "application") => Ok(object(XlObj::Application)),
            (part, "parent") if part.is_rule() => Ok(object(XlObj::Feature(c.range, Feature::FormatConditions))),
            (ConditionPart::ScaleColor(i), "parent") => child(ConditionPart::ScaleCriterion(i)),
            (ConditionPart::Border(_), "parent") => child(ConditionPart::Borders),
            (ConditionPart::ScaleCriterion(_), "parent") => child(ConditionPart::ScaleCriteria),
            (ConditionPart::IconCriterion(_), "parent") => child(ConditionPart::IconCriteria),
            (_, "parent") => child(root),
            (ConditionPart::ScaleCriteria | ConditionPart::IconCriteria, "count") => {
                let key = if c.part == ConditionPart::ScaleCriteria { "criteria" } else { "iconCriteria" };
                Ok(Value::Long(meta.get(key).and_then(Json::as_array).ok_or_else(invalid)?.len() as i32))
            }
            (ConditionPart::Borders, "count") => Ok(Value::Long(4)),
            (ConditionPart::ScaleCriterion(i), "formatcolor") => child(ConditionPart::ScaleColor(i)),
            (ConditionPart::DataBar, "barcolor") => child(ConditionPart::BarColor),
            (ConditionPart::DataBar, "minpoint") => child(ConditionPart::MinPoint),
            (ConditionPart::DataBar, "maxpoint") => child(ConditionPart::MaxPoint),
            (part, "font" | "interior") if part.is_rule() => {
                if meta.get(p).is_none_or(Json::is_null) {
                    return Err(VbaError::with(438, "This conditional format has no differential style"));
                }
                Ok(object(XlObj::FormatCondition(ConditionRef { part: if p == "font" { ConditionPart::Font } else { ConditionPart::Interior }, ..c })))
            }
            (part, "appliesto") if part.is_rule() => {
                let list = meta.get("ranges").and_then(Json::as_array).ok_or_else(invalid)?;
                let ranges = list
                    .iter()
                    .map(|v| {
                        let (r1, c1, r2, c2) = v.as_str().and_then(parse_a1).ok_or_else(invalid)?;
                        Ok(XlRange { sheet: c.range.sheet, r1, c1, r2, c2 })
                    })
                    .collect::<R<Vec<_>>>()?;
                if let [r] = ranges.as_slice() { Ok(object(XlObj::Range(*r))) } else { Ok(object(XlObj::MultiRange(Rc::new(ranges)))) }
            }
            (part, "delete" | "setfirstpriority" | "setlastpriority") if part.is_rule() => {
                self.condition_call(
                    host,
                    c,
                    match p {
                        "delete" => "delete",
                        "setfirstpriority" => "first",
                        _ => "last",
                    },
                    json!({}),
                )?;
                Ok(Value::Empty)
            }
            _ => {
                let data = if c.part.is_rule() { &meta } else { meta.get(c.part.tag()).ok_or_else(invalid)? };
                let v = data.get(p).ok_or_else(|| VbaError::new(438))?;
                if v.is_null() {
                    return Err(VbaError::with(1004, "Property is unavailable for this conditional format"));
                }
                Ok(if let Some(n) = v.as_i64() { Value::Long(i32::try_from(n).map_err(|_| invalid())?) } else { to_value(v) })
            }
        }
    }
    pub(super) fn condition_assign(&mut self, host: &mut dyn Host, c: ConditionRef, p: &str, args: Args, v: &Value) -> R<()> {
        if !args.is_empty() {
            return Err(VbaError::new(450));
        }
        let value = if c.part.is_rule() {
            match p {
                "priority" | "rank" | "topbottom" | "abovebelow" | "numstddev" | "dupeunique" | "barfilltype" => json!(v.to_i32()?),
                "stopiftrue" | "percent" | "showvalue" | "reverseorder" | "showicononly" => json!(v.to_bool()?),
                "numberformat" => json!(v.to_str()?),
                _ => return Err(VbaError::new(438)),
            }
        } else {
            match (c.part, p) {
                (ConditionPart::Condition, "priority")
                | (ConditionPart::Font | ConditionPart::Interior, "color" | "colorindex")
                | (ConditionPart::Font, "underline")
                | (ConditionPart::Interior, "pattern") => json!(v.to_i32()?),
                (ConditionPart::Condition, "stopiftrue") | (ConditionPart::Font, "bold" | "italic" | "strikethrough") => json!(v.to_bool()?),
                (ConditionPart::Condition, "numberformat") => json!(v.to_str()?),
                (ConditionPart::Border(_) | ConditionPart::Borders, "color" | "colorindex" | "weight" | "linestyle")
                | (ConditionPart::ScaleColor(_) | ConditionPart::BarColor, "color" | "colorindex")
                | (ConditionPart::ScaleCriterion(_) | ConditionPart::IconCriterion(_), "type" | "operator") => json!(v.to_i32()?),
                (ConditionPart::ScaleCriterion(_) | ConditionPart::IconCriterion(_), "value") => formula(v)?,
                _ => return Err(VbaError::new(438)),
            }
        };
        self.condition_call(host, c, "set", json!({"property":p,"value":value}))?;
        Ok(())
    }
}
