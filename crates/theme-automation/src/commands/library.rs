//! Commands that change the library or the suite choice.

use craft_theme::edit::copy_of;
use serde_json::{Map, Value, json};

use super::{flag, text, theme_id, theme_or_shown};
use crate::error::{Code, CommandError};
use crate::host::Host;
use crate::plan::{fix_proposals, plan, scope_of};

/// `theme.new`: `base` copied under `name` into the library, as New Theme does.
pub(super) fn theme_new(host: &mut dyn Host, params: &Map<String, Value>) -> Result<Value, CommandError> {
    let base = theme_id(params, "base")?.ok_or_else(|| CommandError::invalid("base"))?;
    let name = text(params, "name")?.ok_or_else(|| CommandError::invalid("name"))?;
    let base = host.load(&base)?;
    let theme = copy_of(base.theme(), name).ok_or_else(|| CommandError::invalid("name"))?;
    let id = host.create(theme)?;
    Ok(json!({ "theme": id.as_str(), "version": 1 }))
}

/// `theme.edit`: the ops as one change and one save.
pub(super) fn theme_edit(host: &mut dyn Host, params: &Map<String, Value>) -> Result<Value, CommandError> {
    let id = theme_or_shown(host, params)?;
    let loaded = host.load(&id)?;
    let planned = plan("theme.edit", &Value::Object(params.clone()), &loaded)?;
    let committed = host.commit(&loaded, &planned)?;
    Ok(json!({ "theme": id.as_str(), "version": committed.version, "changed": committed.changed }))
}

/// `theme.fixContrast`: the proposals, counted; with `apply`, written as one change.
pub(super) fn theme_fix_contrast(host: &mut dyn Host, params: &Map<String, Value>) -> Result<Value, CommandError> {
    let id = theme_or_shown(host, params)?;
    let apply = flag(params, "apply")?;
    let loaded = host.load(&id)?;
    let params = Value::Object(params.clone());
    let scope = scope_of(&params)?;
    let fixes: Vec<Value> = fix_proposals(loaded.theme(), &scope, !apply)
        .iter()
        .map(|fix| {
            let modes: Vec<Value> = fix
                .modes
                .iter()
                .map(|(mode, from, to)| json!({ "mode": craft_theme::code::mode_code(*mode), "from": from.to_hex(), "to": to.to_hex() }))
                .collect();
            let mut row = json!({ "role": fix.fg.path(), "modes": modes, "fixes": fix.fixes });
            if !apply {
                row["left"] = json!(fix.left);
                row["breaks"] = json!(fix.breaks);
            }
            row
        })
        .collect();
    if !apply {
        return Ok(json!({ "theme": id.as_str(), "fixes": fixes, "applied": false }));
    }
    let planned = plan("theme.fixContrast", &params, &loaded)?;
    let committed = host.commit(&loaded, &planned)?;
    Ok(json!({ "theme": id.as_str(), "fixes": fixes, "applied": committed.changed, "version": committed.version }))
}

/// `themeWorkspace.useInAllApps`.
pub(super) fn use_in_all_apps(host: &mut dyn Host, params: &Map<String, Value>) -> Result<Value, CommandError> {
    let id = theme_or_shown(host, params)?;
    host.use_in_all_apps(&id)?;
    Ok(json!({ "theme": id.as_str() }))
}

/// `themeWorkspace.deleteFromLibrary`.
pub(super) fn delete_from_library(host: &mut dyn Host, params: &Map<String, Value>) -> Result<Value, CommandError> {
    let id = theme_or_shown(host, params)?;
    if id.is_builtin() {
        return Err(CommandError::new(Code::BuiltinReadOnly).detail(id.to_string()));
    }
    host.delete(&id)?;
    Ok(json!({ "theme": id.as_str(), "deleted": true }))
}
