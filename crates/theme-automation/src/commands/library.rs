//! Commands that change the library or the suite choice.

use craft_theme::edit::copy_of;
use serde_json::{Map, Value, json};

use super::read::issue_rows;
use super::{flag, text, theme_id, theme_or_shown};
use crate::error::{Code, CommandError};
use crate::host::Host;
use crate::plan::{converted_steps, fix_planned, fix_proposals, hand_set, include_breaks, plan, scope_of, touched_seeds};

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
    let mut result = json!({ "theme": id.as_str(), "version": committed.version, "changed": committed.changed });
    // What each touched seed still leaves overridden, counted as the seed row does, in the mode the op names.
    let after = planned.apply(loaded.theme()).map_err(|e| CommandError::invalid(e.to_string()))?;
    let mut seeds = Map::new();
    let mut next = Vec::new();
    for (seed, mode) in touched_seeds(params.get("ops")) {
        let count = hand_set(&after, seed, mode).len();
        let name = craft_theme::code::seed_code(seed);
        seeds.insert(name.to_owned(), json!({ "overrides": count }));
        if count > 0 {
            next.push(json!({ "theme": id.as_str(), "ops": [{ "seed": name, "clear": "overrides" }] }));
        }
    }
    let converted = converted_steps(params.get("ops"), loaded.theme());
    if !converted.is_empty() {
        result["converted"] = Value::Array(converted);
    }
    if !seeds.is_empty() {
        result["seeds"] = Value::Object(seeds);
    }
    if !next.is_empty() {
        result["next"] = json!({ "command": "theme.edit", "send_alone": next });
    }
    Ok(result)
}

/// `theme.fixContrast`: the proposals, counted. The ones that break no passing pair are `use`d; `includeBreaks` adds
/// the rest. With `apply` the used ones are written as one change. The dry run and the apply answer alike: `fixes`
/// (each with `use`), `failing` before and after the used fixes, and the pairs that fail after them.
pub(super) fn theme_fix_contrast(host: &mut dyn Host, params: &Map<String, Value>) -> Result<Value, CommandError> {
    let id = theme_or_shown(host, params)?;
    let apply = flag(params, "apply")?;
    let loaded = host.load(&id)?;
    let params = Value::Object(params.clone());
    let scope = scope_of(&params)?;
    let all = fix_proposals(loaded.theme(), &scope);
    let used = craft_theme::report::default_fixes(&all, include_breaks(&params)?);
    let planned = fix_planned(loaded.theme(), &scope, &used);
    let fixes: Vec<Value> = all
        .iter()
        .map(|fix| {
            let modes: Vec<Value> = fix
                .modes
                .iter()
                .map(|(mode, from, to)| json!({ "mode": craft_theme::code::mode_code(*mode), "from": from.to_hex(), "to": to.to_hex() }))
                .collect();
            json!({ "role": fix.fg.path(), "modes": modes, "fixes": fix.fixes, "left": fix.left, "breaks": fix.breaks, "use": used.iter().any(|u| u.fg == fix.fg) })
        })
        .collect();
    let before = issue_rows(loaded.theme(), scope.app.as_ref(), &[scope.contrast]);
    let after = planned.apply(loaded.theme()).map_err(|e| CommandError::invalid(e.to_string()))?;
    let failing = issue_rows(&after, scope.app.as_ref(), &[scope.contrast]);
    let mut result = json!({
        "theme": id.as_str(),
        "fixes": fixes,
        "failing": { "before": before.len(), "after": failing.len() },
        "nowFailing": failing,
        "applied": false,
    });
    if apply {
        let committed = host.commit(&loaded, &planned)?;
        result["applied"] = json!(committed.changed);
        result["version"] = json!(committed.version);
    }
    Ok(result)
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
    let deleted = host.delete(&id)?;
    Ok(json!({ "theme": id.as_str(), "deleted": deleted }))
}
