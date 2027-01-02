use std::io::Write;

use serde_json::Value;

use crate::error::Result;

pub(crate) fn print_json(out: &mut dyn Write, value: &Value) -> Result {
    writeln!(out, "{}", serde_json::to_string_pretty(value)?)?;
    Ok(())
}

/// One line of `error: <code>: <detail>` from a command error object `{error, next?, detail?}`.
pub(crate) fn error_line(error: &Value) -> String {
    let code = error.get("error").and_then(Value::as_str).unwrap_or("failed");
    let mut line = format!("error: {code}");
    if let Some(detail) = error.get("detail").and_then(Value::as_str) {
        line.push_str(": ");
        line.push_str(detail);
    }
    if let Some(next) = error.get("next").and_then(Value::as_str) {
        line.push_str(&format!(" (next: {next})"));
    }
    line
}
