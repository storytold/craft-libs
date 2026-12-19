//! The subcommands, over craft-theme-automation's command layer.

use std::io::Write;

use craft_theme_automation::{COMMANDS, Files, Headless, check_bytes, entry_matches, find, list_entry, run_batch};
use craft_theme_store::{Store, StoreOptions, SuiteDir};
use serde_json::{Value, json};

use crate::error::{Error, Result};
use crate::output::{error_line, print_json};

pub(crate) fn commands(out: &mut dyn Write, id: Option<&str>, filter: Option<&str>, json: bool) -> Result {
    if let Some(id) = id {
        let spec = find(id).ok_or_else(|| Error::Failed(format!("error: not-found: {id}")))?;
        let entry = list_entry(spec);
        if json {
            return print_json(out, &entry);
        }
        writeln!(out, "{}  [{}]  {}", spec.id, entry["effect"].as_str().unwrap_or(""), spec.title)?;
        writeln!(out, "params: {}", spec.params)?;
        return Ok(());
    }
    let entries: Vec<Value> = COMMANDS.iter().map(list_entry).filter(|entry| filter.is_none_or(|f| entry_matches(entry, f))).collect();
    if json {
        return print_json(out, &Value::Array(entries));
    }
    for entry in &entries {
        writeln!(
            out,
            "{}  [{}]  {}",
            entry["id"].as_str().unwrap_or(""),
            entry["effect"].as_str().unwrap_or(""),
            entry["title"].as_str().unwrap_or("")
        )?;
    }
    Ok(())
}

pub(crate) fn run(out: &mut dyn Write, err: &mut dyn Write, dir: &SuiteDir, cmd: &[String], params: &[String], json: bool) -> Result {
    if params.len() > cmd.len() {
        return Err(Error::Usage("more --params than --cmd".into()));
    }
    let mut steps = Vec::new();
    for (i, id) in cmd.iter().enumerate() {
        let value = match params.get(i) {
            None => json!({}),
            Some(text) => match serde_json::from_str::<Value>(text) {
                Ok(value) if value.is_object() => value,
                Ok(_) => return Err(Error::Usage(format!("--params {}: not a JSON object", i + 1))),
                Err(e) => return Err(Error::Usage(format!("--params {}: {e}", i + 1))),
            },
        };
        steps.push((id.as_str(), value));
    }
    let store = Store::open(dir, StoreOptions::new(concat!("themecraft-cli ", env!("CARGO_PKG_VERSION"))));
    let mut host = Headless::new(Some(store), Files::Trusted);
    let batch = run_batch(&mut host, steps.iter().map(|(id, params)| (*id, params)), true);
    if json {
        print_json(out, &batch)?;
    } else {
        for result in batch["results"].as_array().into_iter().flatten() {
            if let Some(value) = result.get("result") {
                writeln!(out, "{}", result["id"].as_str().unwrap_or(""))?;
                print_json(out, value)?;
            }
        }
    }
    let mut failed = false;
    for result in batch["results"].as_array().into_iter().flatten() {
        if let Some(error) = result.get("error") {
            failed = true;
            writeln!(err, "{}", error_line(error))?;
        }
    }
    if failed { Err(Error::Failed(String::new())) } else { Ok(()) }
}

pub(crate) fn check(out: &mut dyn Write, files: &[String], json: bool) -> Result {
    let mut reports = Vec::new();
    for file in files {
        let mut report = match std::fs::read(file) {
            Ok(bytes) => check_bytes(&bytes),
            Err(e) => json!({ "errors": [{ "path": "", "message": format!("cannot read: {e}") }], "unknown_keys": [], "warnings": [] }),
        };
        report["file"] = json!(file);
        reports.push(report);
    }
    let count = |report: &Value, key: &str| report[key].as_array().map_or(0, Vec::len);
    let errors: usize = reports.iter().map(|r| count(r, "errors")).sum();
    if json {
        print_json(out, &Value::Array(reports))?;
    } else {
        let mut warnings = 0;
        for report in &reports {
            writeln!(out, "{}", report["file"].as_str().unwrap_or(""))?;
            for e in report["errors"].as_array().into_iter().flatten() {
                let (path, message) = (e["path"].as_str().unwrap_or(""), e["message"].as_str().unwrap_or(""));
                if path.is_empty() { writeln!(out, "  error: {message}")? } else { writeln!(out, "  error: {path}: {message}")? }
            }
            for k in report["unknown_keys"].as_array().into_iter().flatten() {
                writeln!(out, "  warning: {}: {}", k["path"].as_str().unwrap_or(""), k["message"].as_str().unwrap_or(""))?;
            }
            for w in report["warnings"].as_array().into_iter().flatten() {
                writeln!(
                    out,
                    "  warning: {}: {} on {}: {:.2}:1 (minimum {})",
                    w["appearance"].as_str().unwrap_or(""),
                    w["fg"].as_str().unwrap_or(""),
                    w["bg"].as_str().unwrap_or(""),
                    w["ratio"].as_f64().unwrap_or(0.0),
                    w["minimum"]
                )?;
            }
            warnings += count(report, "unknown_keys") + count(report, "warnings");
        }
        writeln!(out, "{} file(s) checked: {errors} error(s), {warnings} warning(s)", reports.len())?;
    }
    if errors > 0 { Err(Error::Failed(String::new())) } else { Ok(()) }
}

pub(crate) fn schema(out: &mut dyn Write) -> Result {
    print_json(out, &craft_theme::format::schema())
}
