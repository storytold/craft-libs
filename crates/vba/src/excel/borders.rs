//! Border objects use the host's existing cell style engine.
use super::{Args, Excel, Host, Json, R, Value, VbaError, XlObj, XlRange, json};
impl Excel {
    pub(super) fn border_member_or_object(&mut self, host: &mut dyn Host, r: XlRange, args: Args, named: &[(String, Value)]) -> R<Value> {
        if args.is_empty() && named.is_empty() {
            return Ok(Value::Object(crate::vba::value::Obj::Xl(XlObj::Borders(r, None))));
        }
        self.border_member(host, r, None, "item", args, named)
    }

    pub(super) fn border_member(&mut self, host: &mut dyn Host, r: XlRange, index: Option<u8>, name: &str, args: Args, named: &[(String, Value)]) -> R<Value> {
        if name == "item" && index.is_none() {
            let bound = super::operations::bind(args, named, &["Index"], 1)?;
            let n = bound.first().ok_or(VbaError::new(449))?.to_i32()?;
            if !(5..=12).contains(&n) {
                return Err(VbaError::new(9));
            }
            return Ok(Value::Object(crate::vba::value::Obj::Xl(XlObj::Borders(r, Some(n as u8)))));
        }
        if !args.is_empty() || !named.is_empty() {
            return Err(VbaError::new(450));
        }
        match name {
            "count" if index.is_none() => Ok(Value::Long(4)),
            "parent" => Ok(Value::Object(crate::vba::value::Obj::Xl(XlObj::Range(r)))),
            "color" | "colorindex" | "weight" | "linestyle" | "value" => {
                let key = border_key(name);
                let out = self.load(host, self.border_path(r, index), &[key])?;
                match out.get(key) {
                    Some(Json::Null) => Ok(Value::Null),
                    Some(v) => Ok(Value::Long(v.as_i64().and_then(|n| i32::try_from(n).ok()).ok_or(VbaError::new(1004))?)),
                    None => Err(VbaError::new(1004)),
                }
            }
            _ => Err(VbaError::new(438)),
        }
    }
    pub(super) fn border_path(&self, r: XlRange, index: Option<u8>) -> Json {
        let mut path = self.sub_path(&r, &["format"]);
        if let Some(a) = path.as_array_mut() {
            a.push(json!({"m":"getBorders","a":[index]}));
        }
        path
    }
    pub(super) fn assign_border(&mut self, host: &mut dyn Host, r: XlRange, index: Option<u8>, name: &str, args: Args, value: &Value) -> R<()> {
        if !args.is_empty() {
            return Err(VbaError::new(450));
        }
        if !matches!(name, "color" | "colorindex" | "weight" | "linestyle" | "value") {
            return Err(VbaError::new(438));
        }
        let n = value.to_i32()?;
        let valid = match name {
            "color" => (0..=0xffffff).contains(&n),
            "colorindex" => (1..=56).contains(&n) || matches!(n, -4105 | -4142),
            "weight" => matches!(n, 1 | 2 | -4138 | 4),
            _ => matches!(n, 1 | -4142 | -4115 | -4118 | -4119 | 4 | 5 | 13),
        };
        if !valid || r.count() > 100_000 {
            return Err(VbaError::new(1004));
        }
        self.write(host, json!({"op":"set","path":self.border_path(r,index),"prop":border_key(name),"value":n}))
    }
}
fn border_key(name: &str) -> &str {
    match name {
        "colorindex" => "colorIndex",
        "linestyle" | "value" => "lineStyle",
        _ => name,
    }
}
