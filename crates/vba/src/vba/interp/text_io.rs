//! Sequential text statements use the same explicitly authorized host file capability.
#[cfg(test)]
use super::Program;

use super::{Expr, Interp, Ty, Value, VbaError, X, compile_err, default_of, json};
use crate::vba::ast::PrintItem;
use chrono::{Datelike, Timelike};
use serde_json::Value as Json;
const MAX: usize = 1 << 20;
impl Interp<'_> {
    fn text_number(&mut self, expr: &Expr) -> X<i64> {
        let value = self.eval_value(expr)?;
        self.x(value.to_i64())
    }
    fn print_bytes(&mut self, number: i64, bytes: &[u8], total: &mut usize, wrap: bool) -> X<()> {
        *total = total.checked_add(bytes.len()).filter(|n| *n <= MAX).ok_or_else(|| self.fail(VbaError::new(7)))?;
        if !bytes.is_empty() {
            self.file_call(json!({"op":"print","number":number,"data":crate::base64::encode(bytes),"wrap":if wrap {"chars"} else {"none"}}))?;
        }
        Ok(())
    }
    fn print_column(&mut self, number: i64) -> X<usize> {
        self.channel_info(number).map(|(column, _)| column)
    }
    /// Sequential channel state: the current column and the maximum line length set by `Width #`.
    fn channel_info(&mut self, number: i64) -> X<(usize, u64)> {
        let info = self.file_call(json!({"op":"info","number":number}))?;
        if !matches!(info.get("mode").and_then(Json::as_str), Some("output" | "append")) {
            return Err(self.fail(VbaError::new(54)));
        }
        let column = info
            .get("column")
            .and_then(Json::as_u64)
            .and_then(|n| usize::try_from(n).ok())
            .filter(|n| *n <= 8 << 20)
            .ok_or_else(|| self.fail(VbaError::new(57)))?;
        let width = info.get("width").and_then(Json::as_u64).unwrap_or(0);
        Ok((column, width))
    }
    fn print_text(&self, value: &Value) -> X<String> {
        Ok(match value {
            Value::Empty => String::new(),
            Value::Null => "Null".into(),
            Value::Error(code) => format!("Error {code}"),
            Value::Bool(v) => if *v { "True" } else { "False" }.into(),
            Value::Str(text) => text.to_string(),
            Value::Date(serial) => {
                let dt = self.x(crate::vba::dates::date(value))?;
                let date = if serial.trunc() != 0.0 { format!("{}/{}/{}", dt.month(), dt.day(), dt.year()) } else { String::new() };
                let time = if serial.fract() != 0.0 || date.is_empty() {
                    format!(
                        "{}:{:02}:{:02} {}",
                        if dt.hour() % 12 == 0 { 12 } else { dt.hour() % 12 },
                        dt.minute(),
                        dt.second(),
                        if dt.hour() < 12 { "AM" } else { "PM" }
                    )
                } else {
                    String::new()
                };
                format!("{date}{}{time}", if !date.is_empty() && !time.is_empty() { " " } else { "" })
            }
            Value::Array(_) | Value::Record(_) | Value::Object(_) | Value::Nothing | Value::Missing => return Err(self.fail(VbaError::new(13))),
            numeric => format!(" {} ", self.x(numeric.to_str())?),
        })
    }
    /// The `Write #` output string of one value ([MS-VBAL] 5.4.5.9).
    fn write_text(&self, value: &Value) -> X<String> {
        Ok(match value {
            Value::Null => "#NULL#".into(),
            Value::Bool(v) => if *v { "#TRUE#" } else { "#FALSE#" }.into(),
            Value::Error(code) => format!("#ERROR {code}#"),
            Value::Str(text) => format!("\"{text}\""),
            Value::Date(serial) => {
                let dt = self.x(crate::vba::dates::date(value))?;
                // The universal date format writes only the part provided: a zero fraction
                // writes the date only, a zero whole part writes the time only, and the
                // epoch 1899-12-30 00:00:00 writes its date.
                let date =
                    if serial.fract() == 0.0 || serial.trunc() != 0.0 { format!("{:04}-{:02}-{:02}", dt.year(), dt.month(), dt.day()) } else { String::new() };
                let time = if serial.fract() != 0.0 { format!("{:02}:{:02}:{:02}", dt.hour(), dt.minute(), dt.second()) } else { String::new() };
                format!("#{date}{}{time}#", if date.is_empty() || time.is_empty() { "" } else { " " })
            }
            Value::Empty => "\"\"".into(),
            Value::Array(_) | Value::Record(_) | Value::Object(_) | Value::Nothing | Value::Missing => return Err(self.fail(VbaError::new(13))),
            numeric => self.x(numeric.to_str())?,
        })
    }
    pub(super) fn file_print(&mut self, number: &Expr, items: &[PrintItem]) -> X<()> {
        let number = self.text_number(number)?;
        self.print_column(number)?;
        let mut total = 0;
        for item in items {
            match item {
                PrintItem::Expression(expr) => {
                    let value = self.eval_value(expr)?;
                    let text = self.print_text(&value)?;
                    if text.len() > MAX * 3 {
                        return Err(self.fail(VbaError::new(7)));
                    }
                    let (bytes, _, invalid) = encoding_rs::WINDOWS_1252.encode(&text);
                    if invalid {
                        return Err(self.fail(VbaError::with(5, "Text file output is not representable in Windows-1252")));
                    }
                    self.print_bytes(number, &bytes, &mut total, true)?;
                }
                PrintItem::Space(expr) => {
                    let value = self.eval_value(expr)?;
                    let count = self.x(value.to_i16())?;
                    if count < 0 {
                        return Err(self.fail(VbaError::new(5)));
                    }
                    self.file_call(json!({"op":"spc","number":number,"count":count}))?;
                }
                PrintItem::Tab(expr) => {
                    let (mut column, width) = self.channel_info(number)?;
                    let target = if let Some(expr) = expr {
                        let value = self.eval_value(expr)?;
                        let target = self.x(value.to_i16())?;
                        if target < 1 {
                            return Err(self.fail(VbaError::new(5)));
                        }
                        let mut t = target as usize;
                        // [MS-VBAL] 5.4.5.8: a tab number past the line width wraps by modulo;
                        // columns are one-based, so the last column stays inside the width.
                        if width > 0 && t > width as usize {
                            t %= width as usize;
                            if t == 0 {
                                t = width as usize;
                            }
                        }
                        Some(t - 1)
                    } else {
                        None
                    };
                    let count = if let Some(target) = target {
                        if target < column {
                            self.print_bytes(number, b"\r\n", &mut total, false)?;
                            column = 0;
                        }
                        target.saturating_sub(column)
                    } else {
                        14 - column % 14
                    };
                    self.print_bytes(number, &vec![b' '; count], &mut total, false)?;
                }
                PrintItem::Comma => {
                    let column = self.print_column(number)?;
                    self.print_bytes(number, &vec![b' '; 14 - column % 14], &mut total, false)?;
                }
                PrintItem::Semicolon => {}
            }
        }
        if !matches!(items.last(), Some(PrintItem::Semicolon | PrintItem::Comma)) {
            self.print_bytes(number, b"\r\n", &mut total, false)?;
        }
        Ok(())
    }
    pub(super) fn file_write(&mut self, number: &Expr, items: &[PrintItem]) -> X<()> {
        let number = self.text_number(number)?;
        self.print_column(number)?;
        let mut total = 0;
        for (index, item) in items.iter().enumerate() {
            let charpos = items.get(index + 1);
            let final_clause = !items.get(index + 1..).is_some_and(|rest| rest.iter().any(|i| !matches!(i, PrintItem::Comma | PrintItem::Semicolon)));
            match item {
                PrintItem::Expression(expr) => {
                    let value = self.eval_value(expr)?;
                    let text = self.write_text(&value)?;
                    if text.len() > MAX * 3 {
                        return Err(self.fail(VbaError::new(7)));
                    }
                    let (bytes, _, invalid) = encoding_rs::WINDOWS_1252.encode(&text);
                    if invalid {
                        return Err(self.fail(VbaError::with(5, "Text file output is not representable in Windows-1252")));
                    }
                    self.print_bytes(number, &bytes, &mut total, true)?;
                    // A comma follows the value unless this is the final clause and its char
                    // position is neither "," nor an explicit ";" ([MS-VBAL] 5.4.5.9).
                    if !final_clause || matches!(charpos, Some(PrintItem::Comma | PrintItem::Semicolon)) {
                        self.print_bytes(number, b",", &mut total, false)?;
                    }
                }
                PrintItem::Space(expr) => {
                    let value = self.eval_value(expr)?;
                    let count = self.x(value.to_i16())?;
                    if count < 0 {
                        return Err(self.fail(VbaError::new(5)));
                    }
                    self.file_call(json!({"op":"spc","number":number,"count":count}))?;
                    if matches!(charpos, Some(PrintItem::Comma)) {
                        self.print_bytes(number, b",", &mut total, false)?;
                    }
                }
                PrintItem::Tab(Some(expr)) => {
                    let (mut column, width) = self.channel_info(number)?;
                    let value = self.eval_value(expr)?;
                    let target = self.x(value.to_i16())?;
                    if target < 1 {
                        return Err(self.fail(VbaError::new(5)));
                    }
                    let mut t = target as usize;
                    if width > 0 && t > width as usize {
                        t %= width as usize;
                        if t == 0 {
                            t = width as usize;
                        }
                    }
                    let target = t - 1;
                    if target < column {
                        self.print_bytes(number, b"\r\n", &mut total, false)?;
                        column = 0;
                    }
                    self.print_bytes(number, &vec![b' '; target.saturating_sub(column)], &mut total, false)?;
                    if matches!(charpos, Some(PrintItem::Comma)) {
                        self.print_bytes(number, b",", &mut total, false)?;
                    }
                }
                // A Tab clause without a number writes a comma character ([MS-VBAL] 5.4.5.9).
                PrintItem::Tab(None) => {
                    self.print_bytes(number, b",", &mut total, false)?;
                    if matches!(charpos, Some(PrintItem::Comma)) {
                        self.print_bytes(number, b",", &mut total, false)?;
                    }
                }
                PrintItem::Comma | PrintItem::Semicolon => {}
            }
        }
        if !matches!(items.last(), Some(PrintItem::Semicolon | PrintItem::Comma)) {
            self.print_bytes(number, b"\r\n", &mut total, false)?;
        }
        Ok(())
    }
    pub(super) fn file_width(&mut self, number: &Expr, width: &Expr) -> X<()> {
        let number = self.text_number(number)?;
        let value = self.eval_value(width)?;
        let width = self.x(value.to_i16())?;
        if !(0..=255).contains(&width) {
            return Err(self.fail(VbaError::new(5)));
        }
        self.file_call(json!({"op":"width","number":number,"width":width}))?;
        Ok(())
    }
    pub(super) fn file_input(&mut self, number: &Expr, targets: &[Expr]) -> X<()> {
        let depth = self.eval_depth;
        self.eval_depth = depth.saturating_add(1);
        let result = self.input_inner(number, targets);
        self.eval_depth = depth;
        result
    }
    fn input_inner(&mut self, number: &Expr, targets: &[Expr]) -> X<()> {
        let number = self.text_number(number)?;
        for target in targets {
            self.input_one(number, target)?;
        }
        Ok(())
    }
    fn input_one(&mut self, number: i64, target: &Expr) -> X<()> {
        if let Expr::Name(n) = target {
            self.var(n)?;
        }
        let (slot, _leases) = self.alignment_reference(target)?.ok_or_else(|| self.fail(compile_err("Input # requires addressable variables")))?;
        let (ty, array) = (slot.borrow().ty, slot.borrow().array);
        if array || matches!(ty, Ty::Object | Ty::Record) {
            return Err(self.fail(compile_err("Input # cannot read into whole arrays, objects or user-defined types")));
        }
        let hint = match ty {
            Ty::String => "string",
            Ty::Boolean => "boolean",
            Ty::Date => "date",
            Ty::Variant => "variant",
            _ => "numeric",
        };
        let field = self.file_call(json!({"op":"field","number":number,"type":hint}))?;
        let kind = field.get("kind").and_then(Json::as_str).unwrap_or("").to_string();
        let bytes = field.get("data").and_then(Json::as_str).and_then(crate::base64::decode).ok_or_else(|| self.fail(VbaError::new(57)))?;
        let consumed = field.get("consumed").and_then(Json::as_u64).filter(|n| *n <= MAX as u64 + 4).ok_or_else(|| self.fail(VbaError::new(57)))?;
        let text = encoding_rs::WINDOWS_1252.decode_without_bom_handling(&bytes).0.into_owned();
        let value = self.input_value(ty, &kind, &text)?;
        self.store(&slot, value, false)?;
        drop(_leases);
        self.file_call(json!({"op":"advanceField","number":number,"count":consumed}))?;
        Ok(())
    }
    /// The value one `Input #` field produces for a declared type ([MS-VBAL] 5.4.5.10).
    fn input_value(&mut self, ty: Ty, kind: &str, text: &str) -> X<Value> {
        Ok(match kind {
            // A quoted field: String and Variant take the contents, other types their
            // default value.
            "quoted" => match ty {
                Ty::String | Ty::Variant => Value::str(text),
                _ => default_of(ty),
            },
            // A #-delimited literal: #NULL#, #TRUE#, #FALSE#, #ERROR n# or a date.
            "literal" => {
                if text.eq_ignore_ascii_case("NULL") {
                    Value::Null
                } else if text.eq_ignore_ascii_case("TRUE") {
                    Value::Bool(true)
                } else if text.eq_ignore_ascii_case("FALSE") {
                    Value::Bool(false)
                } else if let Some(n) = self.error_field(text) {
                    if ty == Ty::Variant { Value::Error(n) } else { Value::Long(i32::from(n)) }
                } else {
                    self.input_date(text)?
                }
            }
            // An unquoted field: numeric text keeps its characters for the Let-coercion of
            // store(); other data becomes zero, False, "" or Empty depending on the type.
            _ => match ty {
                Ty::String => Value::str(text),
                Ty::Variant => {
                    if text.is_empty() {
                        Value::Empty
                    } else {
                        Value::str(text)
                    }
                }
                Ty::Boolean => {
                    if !text.is_empty() && crate::vba::value::parse_number(text).is_some() {
                        return Err(self.fail(VbaError::new(6)));
                    }
                    Value::Bool(false)
                }
                Ty::Date => return Err(self.fail(VbaError::new(6))),
                _ => {
                    // Write # uses a decimal point even when Let expects a comma.
                    let local;
                    let text = if crate::vba::regional::brazil() && text.contains('.') {
                        local = text.replace('.', ",");
                        &local
                    } else {
                        text
                    };
                    if crate::vba::value::parse_number(text).is_some() { Value::str(text) } else { default_of(ty) }
                }
            },
        })
    }
    fn error_field(&self, text: &str) -> Option<u16> {
        text.to_ascii_lowercase().strip_prefix("error")?.trim().parse::<u16>().ok()
    }
    /// A date literal of the `Write #` universal format: `yyyy-mm-dd[ hh:mm[:ss]]` or a
    /// time-only `hh:mm[:ss]`.
    fn input_date(&self, text: &str) -> X<Value> {
        if let Ok(dt) = crate::vba::dates::text_date(text) {
            return self.x(crate::vba::dates::serial(dt));
        }
        for format in ["%H:%M:%S", "%H:%M"] {
            if let Ok(time) = chrono::NaiveTime::parse_from_str(text, format) {
                return Ok(Value::Date(f64::from(time.num_seconds_from_midnight()) / 86400.0));
            }
        }
        Err(self.fail(VbaError::new(13)))
    }
    pub(super) fn file_line_input(&mut self, number: &Expr, target: &Expr) -> X<()> {
        let depth = self.eval_depth;
        self.eval_depth = depth.saturating_add(1);
        let result = self.line_input_inner(number, target);
        self.eval_depth = depth;
        result
    }
    fn line_input_inner(&mut self, number: &Expr, target: &Expr) -> X<()> {
        let number = self.text_number(number)?;
        if let Expr::Name(n) = target {
            self.var(n)?;
        }
        let (slot, _leases) =
            self.alignment_reference(target)?.ok_or_else(|| self.fail(compile_err("Line Input requires a stored String or Variant variable")))?;
        let var = slot.borrow();
        if var.array || !matches!(var.ty, Ty::String | Ty::Variant) {
            return Err(self.fail(compile_err("Line Input requires a String or Variant variable")));
        }
        drop(var);
        let line = self.file_call(json!({"op":"line","number":number}))?;
        let bytes =
            line.get("data").and_then(Json::as_str).and_then(crate::base64::decode).filter(|b| b.len() <= MAX).ok_or_else(|| self.fail(VbaError::new(57)))?;
        let count = line.get("count").and_then(Json::as_u64).filter(|n| *n <= MAX as u64 + 2).ok_or_else(|| self.fail(VbaError::new(57)))?;
        let text = encoding_rs::WINDOWS_1252.decode_without_bom_handling(&bytes).0.into_owned();
        self.store(&slot, Value::str(text), false)?;
        self.file_call(json!({"op":"advanceLine","number":number,"position":line.get("position"),"count":count}))?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{fakehost::Book, tests::FakeHost};

    fn interp() -> (Program, FakeHost) {
        (Program::new(&[("M".into(), "Sub Main()\r\nEnd Sub".into())]), FakeHost(Book::default()))
    }
    fn written(value: Value) -> String {
        let (p, mut h) = interp();
        let it = Interp::new(&p, &mut h);
        it.write_text(&value).unwrap()
    }
    fn input(ty: Ty, kind: &str, text: &str) -> X<Value> {
        let (p, mut h) = interp();
        let mut it = Interp::new(&p, &mut h);
        it.input_value(ty, kind, text)
    }

    #[test]
    fn write_text_follows_the_universal_field_formats() {
        assert_eq!(written(Value::Empty), "\"\"");
        assert_eq!(written(Value::Null), "#NULL#");
        assert_eq!(written(Value::Bool(true)), "#TRUE#");
        assert_eq!(written(Value::Bool(false)), "#FALSE#");
        assert_eq!(written(Value::Error(2001)), "#ERROR 2001#");
        assert_eq!(written(Value::str("Hello")), "\"Hello\"");
        assert_eq!(written(Value::Int(42)), "42");
        assert_eq!(written(Value::Long(-7)), "-7");
        assert_eq!(written(Value::Double(4.5)), "4.5");
        // The universal date format writes only the part provided ([MS-VBAL] 5.4.5.9).
        assert_eq!(written(Value::Date(0.0)), "#1899-12-30#");
        assert_eq!(written(Value::Date(5.0)), "#1900-01-04#");
        assert_eq!(written(Value::Date(0.5)), "#12:00:00#");
        assert_eq!(written(Value::Date(2.25)), "#1900-01-01 06:00:00#");
        let (p, mut h) = interp();
        let it = Interp::new(&p, &mut h);
        assert_eq!(it.write_text(&Value::Nothing).unwrap_err().err.number, 13);
        assert_eq!(it.write_text(&Value::Missing).unwrap_err().err.number, 13);
    }

    #[test]
    fn input_fields_map_by_declared_type() {
        use Value::{Bool, Empty, Error, Null};
        assert_eq!(input(Ty::String, "quoted", "abc").unwrap(), Value::str("abc"));
        // Quoted data into a non-string declared type becomes its default value.
        assert_eq!(input(Ty::Integer, "quoted", "123").unwrap(), Value::Int(0));
        assert_eq!(input(Ty::Variant, "quoted", "abc").unwrap(), Value::str("abc"));
        // #-literals.
        assert_eq!(input(Ty::Variant, "literal", "NULL").unwrap(), Null);
        assert_eq!(input(Ty::Variant, "literal", "TRUE").unwrap(), Bool(true));
        assert_eq!(input(Ty::Variant, "literal", "FALSE").unwrap(), Bool(false));
        assert_eq!(input(Ty::Variant, "literal", "ERROR 2001").unwrap(), Error(2001));
        assert_eq!(input(Ty::Long, "literal", "ERROR 2001").unwrap(), Value::Long(2001));
        assert_eq!(input(Ty::Variant, "literal", "1899-12-30").unwrap(), Value::Date(0.0));
        assert_eq!(input(Ty::Variant, "literal", "12:00:00").unwrap(), Value::Date(0.5));
        assert_eq!(input(Ty::Date, "literal", "1900-01-01 06:00:00").unwrap(), Value::Date(2.25));
        assert_eq!(input(Ty::Variant, "literal", "nonsense").unwrap_err().err.number, 13);
        // Unquoted data: numeric text keeps its characters for the Let-coercion of store();
        // anything else becomes the default of the declared type ([MS-VBAL] 5.4.5.10).
        assert_eq!(input(Ty::String, "text", "abc").unwrap(), Value::str("abc"));
        let field = written(Value::Double(1.234));
        assert_eq!(field, "1.234");
        assert_eq!(input(Ty::Double, "text", &field).unwrap().to_f64().unwrap(), 1.234);
        assert_eq!(input(Ty::Integer, "text", "123").unwrap(), Value::str("123"));
        assert_eq!(input(Ty::Integer, "text", "abc").unwrap(), Value::Int(0));
        assert_eq!(input(Ty::Integer, "text", "").unwrap(), Value::Int(0));
        assert_eq!(input(Ty::Variant, "text", "").unwrap(), Empty);
        assert_eq!(input(Ty::Variant, "text", "123").unwrap(), Value::str("123"));
        assert_eq!(input(Ty::Boolean, "text", "abc").unwrap(), Bool(false));
        assert_eq!(input(Ty::Boolean, "text", "1").unwrap_err().err.number, 6);
        assert_eq!(input(Ty::Date, "text", "abc").unwrap_err().err.number, 6);
    }
}
