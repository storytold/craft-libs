//! Commands that read or write a file at a path the params name. Over MCP they run through the tools that carry
//! confined paths (`theme_import`, `theme_export`), never `command_run`.

use std::path::Path;

use serde_json::{Map, Value, json};

use super::{flag, text, theme_or_shown};
use crate::error::CommandError;
use crate::host::Host;

/// `theme.exportTheme`: the theme to a file; an existing file only with `replace`.
pub(super) fn theme_export(host: &mut dyn Host, params: &Map<String, Value>) -> Result<Value, CommandError> {
    let id = theme_or_shown(host, params)?;
    let path = text(params, "path")?.ok_or_else(|| CommandError::invalid("path"))?;
    let written = host.export(&id, &crate::export_path(Path::new(path)), flag(params, "replace")?)?;
    Ok(json!({ "theme": id.as_str(), "path": written.display().to_string() }))
}

/// `library.import`: a theme file into the library, as a copy with a free id unless `asCopy` is false.
pub(super) fn library_import(host: &mut dyn Host, params: &Map<String, Value>) -> Result<Value, CommandError> {
    let path = text(params, "path")?.ok_or_else(|| CommandError::invalid("path"))?;
    let as_copy = match params.get("asCopy") {
        None | Some(Value::Null) => true,
        Some(_) => flag(params, "asCopy")?,
    };
    let id = host.import(Path::new(path), as_copy)?;
    Ok(json!({ "theme": id.as_str() }))
}
