//! Range merges and alignment over the existing checked command bridge.
use super::{Args, Excel, Host, Json, MAX_CELLS, R, Value, VbaError, XlObj, XlRange, json, parse_address};

impl Excel {
    pub(super) fn range_format_member(&mut self, host: &mut dyn Host, r: XlRange, p: &str, args: Args, named: &[(String, Value)]) -> R<Value> {
        if p == "merge" {
            if args.len() > 1 {
                return Err(VbaError::new(450));
            }
            let mut across = args.first();
            for (name, value) in named {
                if !name.eq_ignore_ascii_case("Across") {
                    return Err(VbaError::new(448));
                }
                if across.is_some() {
                    return Err(VbaError::new(450));
                }
                across = Some(value);
            }
            let across = across.filter(|v| !matches!(v, Value::Missing)).map(Value::to_bool).transpose()?.unwrap_or(false);
            self.merge_range(host, r, Some(across))?;
            return Ok(Value::Empty);
        }
        if !args.is_empty() || !named.is_empty() {
            return Err(VbaError::new(450));
        }
        if p == "unmerge" {
            self.merge_range(host, r, None)?;
            return Ok(Value::Empty);
        }
        if p == "mergearea" {
            if r.count() != 1 {
                return Err(VbaError::with(1004, "MergeArea requires a single cell"));
            }
            let out = self.load(host, self.range_path(&r), &["mergeArea"])?;
            let (sheet, (r1, c1, r2, c2)) =
                out.get("mergeArea").and_then(Json::as_str).and_then(parse_address).ok_or_else(|| VbaError::with(1004, "Invalid MergeArea response"))?;
            return Ok(Value::Object(crate::vba::value::Obj::Xl(XlObj::Range(XlRange { sheet: self.sheet_id(&sheet), r1, c1, r2, c2 }))));
        }
        let key = property(p).ok_or(VbaError::new(438))?;
        let path = if p == "mergecells" { self.range_path(&r) } else { self.sub_path(&r, &["format"]) };
        let out = self.load(host, path, &[key])?;
        // JSON null on a formatting read means a mixed range, not an empty cell.
        match out.get(key) {
            Some(Json::Null) => Ok(Value::Null),
            Some(Json::Bool(v)) if matches!(p, "mergecells" | "wraptext" | "locked" | "formulahidden") => Ok(Value::Bool(*v)),
            Some(v) if matches!(p, "horizontalalignment" | "verticalalignment") => {
                let n = v.as_i64().and_then(|n| i32::try_from(n).ok()).ok_or(VbaError::new(1004))?;
                Ok(Value::Long(n))
            }
            _ => Err(VbaError::with(1004, "Invalid Range formatting response")),
        }
    }

    fn merge_range(&mut self, host: &mut dyn Host, r: XlRange, across: Option<bool>) -> R<()> {
        if r.count() > MAX_CELLS {
            return Err(VbaError::with(1004, "Merge operations are limited to one million cells"));
        }
        // A merge can discard plain values, including values read before this call.
        // The old cache must also stay discarded if the host rejects the operation.
        self.cache.clear();
        self.used.clear();
        self.wrote = true;
        let (method, args) = match across {
            Some(across) => ("merge", vec![json!(across)]),
            None => ("unmerge", Vec::new()),
        };
        self.call_host(host, self.range_path(&r), method, args)?;
        Ok(())
    }

    pub(super) fn assign_range_format(&mut self, host: &mut dyn Host, r: XlRange, p: &str, args: Args, value: &Value) -> R<()> {
        if !args.is_empty() {
            return Err(VbaError::new(450));
        }
        if p == "mergecells" {
            return self.merge_range(host, r, if value.to_bool()? { Some(false) } else { None });
        }
        if r.count() > MAX_CELLS {
            return Err(VbaError::with(1004, "Formatting operations are limited to one million cells"));
        }
        let v = if matches!(p, "wraptext" | "locked" | "formulahidden") {
            json!(value.to_bool()?)
        } else {
            let n = value.to_i32()?;
            let valid = match p {
                "horizontalalignment" => matches!(n, 1 | -4131 | -4108 | -4152 | 5 | -4130 | 7 | -4117),
                "verticalalignment" => matches!(n, -4160 | -4108 | -4107 | -4130 | -4117),
                _ => false,
            };
            if !valid {
                return Err(VbaError::with(1004, "Invalid alignment constant"));
            }
            json!(n)
        };
        let key = property(p).ok_or(VbaError::new(438))?;
        // Execute at the assignment so On Error can catch protection errors here.
        self.sync(host, vec![json!({"op":"set","path":self.sub_path(&r,&["format"]),"prop":key,"value":v})])?;
        Ok(())
    }
}

fn property(p: &str) -> Option<&'static str> {
    match p {
        "mergecells" => Some("mergeCells"),
        "wraptext" => Some("wrapText"),
        "locked" => Some("locked"),
        "formulahidden" => Some("formulaHidden"),
        "horizontalalignment" => Some("horizontalAlignment"),
        "verticalalignment" => Some("verticalAlignment"),
        _ => None,
    }
}
