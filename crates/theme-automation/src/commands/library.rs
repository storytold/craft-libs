//! Commands that change the library or the suite choice.

use craft_theme::edit::copy_of;
use craft_theme::{AppId, ThemePair, Variants};
use craft_theme_store::{Scope, SelectionChange};
use serde_json::{Map, Value, json};

use super::{flag, text, theme_id, theme_or_shown};
use crate::error::{Code, CommandError};
use crate::host::Host;
use crate::plan::{fix_proposals, hand_set, plan, scope_of, touched_seeds};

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
    if !seeds.is_empty() {
        result["seeds"] = Value::Object(seeds);
    }
    if !next.is_empty() {
        result["next"] = json!({ "command": "theme.edit", "send_alone": next });
    }
    Ok(result)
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

/// `themeWorkspace.use`: the theme in all apps (no `app`) or in one app's own choice, in the modes `mode` names
/// (default every mode it has). A use in all apps replaces the same slots of every app's own choice.
pub(super) fn use_theme(host: &mut dyn Host, params: &Map<String, Value>) -> Result<Value, CommandError> {
    let id = theme_or_shown(host, params)?;
    let variants = host.load(&id)?.theme().variants;
    let app = match text(params, "app")? {
        Some(app) => Some(AppId::parse(app).map_err(|e| CommandError::invalid(format!("app: {e}")))?),
        None => None,
    };
    let (light, dark) = (variants != Variants::DarkOnly, variants != Variants::LightOnly);
    let (light, dark) = match text(params, "mode")? {
        None => (light, dark),
        Some("light") if light => (true, false),
        Some("dark") if dark => (false, true),
        Some("both") if light && dark => (true, true),
        Some(mode @ ("light" | "dark" | "both")) => return Err(CommandError::invalid(format!("mode: {id} has no {mode} variant"))),
        Some(_) => return Err(CommandError::invalid("mode: light, dark or both")),
    };
    let change = match (light, dark) {
        (true, true) => SelectionChange::themes(ThemePair::same(id.clone())),
        (true, false) => SelectionChange::theme_light(id.clone()),
        _ => SelectionChange::theme_dark(id.clone()),
    };
    let scope = app.clone().map_or(Scope::Suite, Scope::App);
    host.use_theme(scope, change)?;
    let modes: Vec<&str> = [(light, "light"), (dark, "dark")].into_iter().filter(|(on, _)| *on).map(|(_, mode)| mode).collect();
    Ok(json!({ "theme": id.as_str(), "app": app.map(|app| app.as_str().to_owned()), "modes": modes }))
}

/// `themeWorkspace.showInApps`.
pub(super) fn show_in_apps(host: &mut dyn Host, params: &Map<String, Value>) -> Result<Value, CommandError> {
    let id = theme_or_shown(host, params)?;
    // Shown unless `shown` is false.
    let shown = params.get("shown").is_none_or(Value::is_null) || flag(params, "shown")?;
    if id.is_builtin() {
        return Err(CommandError::new(Code::BuiltinReadOnly).detail(id.to_string()));
    }
    host.show_in_apps(&id, shown)?;
    Ok(json!({ "theme": id.as_str(), "shown": shown }))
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
