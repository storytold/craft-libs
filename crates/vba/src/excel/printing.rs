//! PageSetup and printing use the host's existing pagination and spooler pipeline.
use super::operations::{bind, put};
use super::{Args, Excel, Host, R, Value, VbaError, XlObj, json, to_json, to_value};
impl Excel {
    pub(super) fn page_setup(&mut self, host: &mut dyn Host, s: usize, p: &str, args: Args, named: &[(String, Value)], value: Option<&Value>) -> R<Value> {
        bind(args, named, &[], 0)?;
        if matches!(p, "parent" | "application") {
            if value.is_some() {
                return Err(VbaError::new(438));
            }
            return Ok(Value::Object(crate::vba::value::Obj::Xl(if p == "parent" { XlObj::Worksheet(s) } else { XlObj::Application })));
        }
        let mut params = json!({"property":p});
        if let Some(v) = value {
            put(&mut params, "value", to_json(v)?)?;
        }
        let out = self.call_host(host, self.sheet_path(s), "pagesetup", vec![params])?;
        Ok(to_value(&out))
    }
    pub(super) fn print_object(&mut self, host: &mut dyn Host, o: &XlObj, method: &str, args: Args, named: &[(String, Value)]) -> R<Value> {
        let preview = method == "printpreview";
        let a = bind(
            args,
            named,
            if preview {
                &["EnableChanges"]
            } else {
                &["From", "To", "Copies", "Preview", "ActivePrinter", "PrintToFile", "Collate", "PrToFileName", "IgnorePrintAreas"]
            },
            0,
        )?;
        let mut p = json!({"preview":preview});
        if preview {
            if let Some(v) = a.first().filter(|v| !matches!(v, Value::Missing))
                && v.to_bool()?
            {
                return Err(VbaError::with(1004, "Editable print preview is not supported; set PageSetup before PrintPreview"));
            }
        } else {
            for (i, key) in ["from", "to", "copies", "preview", "printer", "toFile", "collate", "path", "ignoreAreas"].iter().enumerate() {
                if let Some(v) = a.get(i).filter(|v| !matches!(v, Value::Missing)) {
                    let value = match i {
                        0..=2 => json!(v.to_i32()?),
                        4 | 7 => json!(v.to_str()?),
                        _ => json!(v.to_bool()?),
                    };
                    put(&mut p, key, value)?;
                }
            }
        }
        let path = match o {
            XlObj::Workbook => json!([{"p":"workbook"}]),
            XlObj::Worksheet(s) => self.sheet_path(*s),
            XlObj::Range(r) => self.range_path(r),
            _ => return Err(VbaError::new(1004)),
        };
        self.flush(host)?;
        self.call_host(host, path, "printout", vec![p])?;
        Ok(Value::Empty)
    }
}
