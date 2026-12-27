use super::operations::{bind, put};
use super::{Args, Excel, Host, R, Value, VbaError, XlObj, json};
fn present(v: &Value) -> bool {
    !matches!(v, Value::Missing)
}
impl Excel {
    pub(crate) fn workbook_arguments(p: &str, args: Args, named: &[(String, Value)]) -> R<super::Json> {
        let names: &[&str] = match p {
            "save" => &[],
            "saveas" => &[
                "Filename",
                "FileFormat",
                "Password",
                "WriteResPassword",
                "ReadOnlyRecommended",
                "CreateBackup",
                "AccessMode",
                "ConflictResolution",
                "AddToMru",
                "TextCodepage",
                "TextVisualLayout",
                "Local",
            ],
            "close" => &["SaveChanges", "Filename", "RouteWorkbook"],
            _ => return Err(VbaError::new(438)),
        };
        let a = bind(args, named, names, if p == "saveas" { 1 } else { 0 })?;
        let mut params = json!({});
        if p == "saveas" {
            put(&mut params, "path", json!(a.first().ok_or(VbaError::new(449))?.to_str()?))?;
            if let Some(v) = a.get(1).filter(|v| present(v)) {
                put(&mut params, "format", json!(v.to_i32()?))?;
            }
            for v in a.iter().skip(2).filter(|v| present(v)) {
                if !v.to_str()?.is_empty() && v.to_str()? != "False" && v.to_str()? != "0" {
                    return Err(VbaError::with(1004, "This SaveAs option is not supported"));
                }
            }
        } else if p == "close" {
            if let Some(v) = a.first().filter(|v| present(v)) {
                put(&mut params, "save", json!(v.to_bool()?))?;
            }
            if let Some(v) = a.get(1).filter(|v| present(v)) {
                put(&mut params, "path", json!(v.to_str()?))?;
            }
            if let Some(v) = a.get(2).filter(|v| present(v))
                && v.to_bool()?
            {
                return Err(VbaError::new(1004));
            }
        }
        Ok(params)
    }
    pub(super) fn workbook_member(&mut self, host: &mut dyn Host, p: &str, args: Args, named: &[(String, Value)]) -> R<Value> {
        let params = Self::workbook_arguments(p, args, named)?;
        self.flush(host)?;
        self.call_host(host, json!([{"p":"workbook"}]), p, vec![params])?;
        Ok(Value::Empty)
    }
    pub(super) fn worksheet_member(&mut self, host: &mut dyn Host, sheet: usize, p: &str, args: Args, named: &[(String, Value)]) -> R<Value> {
        let names: &[&str] = match p {
            "copy" | "move" => &["Before", "After"],
            "protect" => &[
                "Password",
                "DrawingObjects",
                "Contents",
                "Scenarios",
                "UserInterfaceOnly",
                "AllowFormattingCells",
                "AllowFormattingColumns",
                "AllowFormattingRows",
                "AllowInsertingColumns",
                "AllowInsertingRows",
                "AllowInsertingHyperlinks",
                "AllowDeletingColumns",
                "AllowDeletingRows",
                "AllowSorting",
                "AllowFiltering",
                "AllowUsingPivotTables",
            ],
            "unprotect" => &["Password"],
            _ => return Err(VbaError::new(438)),
        };
        let a = bind(args, named, names, 0)?;
        let mut params = json!({});
        if matches!(p, "copy" | "move") {
            let specified: Vec<_> = a.iter().enumerate().filter(|(_, v)| present(v)).collect();
            if specified.len() != 1 {
                return Err(VbaError::with(1004, "Copy/Move requires one same-workbook Before or After worksheet"));
            }
            let (i, v) = specified.first().ok_or(VbaError::new(1004))?;
            let target = match v {
                Value::Object(crate::vba::value::Obj::Xl(XlObj::Worksheet(i))) => *i,
                _ => return Err(VbaError::new(13)),
            };
            put(&mut params, "target", self.sheet_path(target))?;
            put(&mut params, "after", json!(*i == 1))?;
        } else {
            if let Some(v) = a.first().filter(|v| present(v)) {
                put(&mut params, "password", json!(v.to_str()?))?;
            }
            if p == "protect" {
                for (i, key) in [
                    (5, "formatCells"),
                    (6, "formatColumns"),
                    (7, "formatRows"),
                    (8, "insertColumns"),
                    (9, "insertRows"),
                    (11, "deleteColumns"),
                    (12, "deleteRows"),
                    (13, "sort"),
                    (14, "autofilter"),
                ] {
                    if let Some(v) = a.get(i).filter(|v| present(v)) {
                        put(&mut params, key, json!(v.to_bool()?))?;
                    }
                }
                for i in [4, 10, 15] {
                    if let Some(v) = a.get(i).filter(|v| present(v))
                        && v.to_bool()?
                    {
                        return Err(VbaError::with(1004, "This protection option is not supported"));
                    }
                }
                if let Some(v) = a.get(2).filter(|v| present(v))
                    && !v.to_bool()?
                {
                    return Err(VbaError::with(1004, "Contents:=False is not supported"));
                }
            }
        }
        self.flush(host)?;
        self.call_host(host, self.sheet_path(sheet), p, vec![params])?;
        self.forget();
        Ok(Value::Empty)
    }
}

impl Excel {
    pub(super) fn palette(&mut self, host: &mut dyn Host, args: Args, named: &[(String, Value)], value: Option<&Value>, reset: bool) -> R<Value> {
        let a = bind(args, named, if reset { &[] } else { &["Index"] }, 0)?;
        let mut p = json!({"reset":reset});
        if let Some(v) = a.first().filter(|v| present(v)) {
            let n = v.to_i32()?;
            if !(1..=56).contains(&n) {
                return Err(VbaError::new(9));
            }
            put(&mut p, "index", json!(n))?;
        }
        if let Some(v) = value {
            let checked = |v: &Value| -> R<i32> {
                let n = v.to_i32()?;
                if !(0..=0xffffff).contains(&n) {
                    return Err(VbaError::new(5));
                }
                Ok(n)
            };
            let converted = if p.get("index").is_some() {
                json!(checked(v)?)
            } else {
                let Value::Array(values) = v else { return Err(VbaError::new(13)) };
                let values = values.borrow();
                if values.bounds.len() != 1 || values.data.len() != 56 {
                    return Err(VbaError::new(5));
                }
                json!(values.data.iter().map(checked).collect::<R<Vec<_>>>()?)
            };
            put(&mut p, "value", converted)?;
        }
        let out = self.call_host(host, json!([{"p":"workbook"}]), "palette", vec![p])?;
        Ok(if let Some(items) = out.as_array() {
            Value::Array(std::rc::Rc::new(std::cell::RefCell::new(super::Array::from_vec(items.iter().map(super::to_value).collect(), 1))))
        } else {
            super::to_value(&out)
        })
    }
}
