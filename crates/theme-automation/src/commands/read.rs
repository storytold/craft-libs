//! Commands that only read.

use craft_theme::code::{self, SourceKind};
use craft_theme::edit::Scope;
use craft_theme::edit::{Key, Seed, base_diff, read};
use craft_theme::format::keys::{CONTRAST_INTENT, KNOB, SHAPE_FIELDS, Spelled, VARIANTS, WELLS};
use craft_theme::report::issue_groups;
use craft_theme::{AppId, ColorToken, Contrast, SUITE_DEFAULT, ThemeDef, ThemeId, builtins, format, where_it_shows};
use serde_json::{Map, Value, json};

use super::{text, theme_or_shown};
use crate::error::CommandError;
use crate::host::Host;
use crate::ops::{CONTRAST_CODES, FOLLOW, contrast_code, key_code, value_json};
use crate::plan::{borrowed, explained_modes, hand_set, scope_of};

/// `format.describe`.
pub(super) fn format_describe(_host: &mut dyn Host, _params: &Map<String, Value>) -> Result<Value, CommandError> {
    Ok(describe())
}

/// What an agent needs to write a theme: seeds and their steps, every role (where it shows, its rule in each mode of
/// the suite's default theme, the backgrounds it is measured on), the source codes, the op spellings and the rules.
pub fn describe() -> Value {
    let default = ThemeId::parse(SUITE_DEFAULT).ok().and_then(|id| builtins().iter().find(|theme| theme.id == id)).or(builtins().first());
    let explained_in = |contrast| default.map(|theme| explained_modes(theme, &craft_theme::edit::Scope::new(None, contrast))).unwrap_or_default();
    let standard = explained_in(Contrast::Standard);
    let high = explained_in(Contrast::High);
    let roles: Vec<Value> = ColorToken::ALL
        .iter()
        .map(|&role| {
            let mut rule = Map::new();
            let mut on = Vec::new();
            for (mode, explained) in &standard {
                if let Some(origin) = explained.color(role) {
                    rule.insert(code::mode_code(*mode).to_owned(), json!(code::derived_code(origin)));
                }
                for pair in explained.pairs.iter().filter(|pair| pair.pair.fg == role) {
                    let bg = pair.pair.bg.path();
                    // One row per background over the modes and both contrasts: the strictest minimum of each, 0 where
                    // the pair is not enforced (a control edge is checked in high contrast only).
                    let minimum = |modes: &[(craft_theme::Mode, craft_theme::Explained)]| {
                        modes
                            .iter()
                            .flat_map(|(_, explained)| explained.pairs.iter())
                            .filter(|other| other.pair.fg == role && other.pair.bg.path() == bg)
                            .map(|other| other.pair.minimum)
                            .fold(0.0, f64::max)
                    };
                    let row = json!({ "bg": bg, "minimum": minimum(&standard), "high": minimum(&high) });
                    if !on.iter().any(|seen: &Value| seen["bg"] == row["bg"]) {
                        on.push(row);
                    }
                }
            }
            json!({ "role": role.path(), "shows": where_it_shows(role), "rule": rule, "pairs": on })
        })
        .collect();
    json!({
        "seeds": Seed::ALL.iter().map(|seed| code::seed_code(*seed)).collect::<Vec<_>>(),
        "steps": [1, 12],
        "codes": {
            "step": "<seed>-<1..12>: accent-9",
            "role": "<role path>: surface.panel",
            "hex": "#rrggbb or #rrggbbaa",
            "follow": FOLLOW,
        },
        "modes": ["light", "dark"],
        "contrast": CONTRAST_CODES,
        "variants": VARIANTS.iter().map(|(name, _)| *name).collect::<Vec<_>>(),
        "contrastIntent": CONTRAST_INTENT.iter().map(|(name, _)| *name).collect::<Vec<_>>(),
        "shape": {
            "fields": SHAPE_FIELDS.iter().map(|(name, _)| *name).collect::<Vec<_>>(),
            "knob": KNOB.iter().map(|(name, _)| *name).collect::<Vec<_>>(),
            "wells": WELLS.iter().map(|(name, _)| *name).collect::<Vec<_>>(),
            "null": "Size preset",
        },
        "roles": roles,
        "rules": [
            "built-ins are read-only: theme.new copies one, with based_on",
            "seeds first, then roles",
            "a colour set by hand is an override; follow drops it",
            "a seed edit leaves the overrides under it in place: theme.edit reports overrides N per touched seed, and {seed, clear: \"overrides\"} removes them",
            "no sizes, spacing or per-part values",
            "one theme.edit is one change and one save; a seed clear or a revert goes alone",
        ],
    })
}

/// `format.schema`.
pub(super) fn format_schema(_host: &mut dyn Host, _params: &Map<String, Value>) -> Result<Value, CommandError> {
    Ok(format::schema())
}

/// `session.info`.
pub(super) fn session_info(host: &mut dyn Host, _params: &Map<String, Value>) -> Result<Value, CommandError> {
    let info = host.info();
    let paths = |roots: &[std::path::PathBuf]| roots.iter().map(|root| root.display().to_string()).collect::<Vec<_>>();
    Ok(json!({
        "route": info.route.as_str(),
        "reason": info.reason,
        "library": info.library,
        "trustedPaths": info.trusted_paths,
        "readRoots": paths(&info.read_roots),
        "writeRoots": paths(&info.write_roots),
        "shown": host.shown().map(|id| id.as_str().to_owned()),
    }))
}

/// `library.list`.
pub(super) fn library_list(host: &mut dyn Host, _params: &Map<String, Value>) -> Result<Value, CommandError> {
    let selection = host.selection().ok();
    let shown = selection.as_ref().map(|s| s.shown_in_apps()).unwrap_or_default();
    let themes: Vec<Value> = host
        .list()?
        .iter()
        .map(|listed| {
            let theme = &listed.theme;
            let used_by: Vec<String> = selection
                .iter()
                .flat_map(|s| s.users(&theme.id))
                .map(|scope| match scope {
                    craft_theme_store::Scope::Suite => "all".to_owned(),
                    craft_theme_store::Scope::App(app) => app.as_str().to_owned(),
                })
                .collect();
            json!({
                "id": theme.id.as_str(),
                "name": theme.name,
                "origin": listed.origin.as_str(),
                "basedOn": theme.based_on.as_ref().map(|on| on.id.as_str().to_owned()),
                "variants": theme.variants.spelling(),
                "version": theme.version,
                "issues": issue_count(theme),
                "shown": theme.id.is_builtin() || shown.contains(&theme.id),
                "usedBy": used_by,
            })
        })
        .collect();
    Ok(json!({ "themes": themes }))
}

/// The failing pairs of `theme` for every app in standard contrast, each pair once over its modes.
fn issue_count(theme: &ThemeDef) -> usize {
    let explained = explained_modes(theme, &craft_theme::edit::Scope::new(None, craft_theme::Contrast::Standard));
    issue_groups(&borrowed(&explained)).len()
}

/// `theme.show`.
pub(super) fn theme_show(host: &mut dyn Host, params: &Map<String, Value>) -> Result<Value, CommandError> {
    let id = theme_or_shown(host, params)?;
    let loaded = host.load(&id)?;
    let text = format::write(&loaded.file)?;
    let file: Value = serde_json::from_str(&text).map_err(|e| CommandError::invalid(e.to_string()))?;
    Ok(json!({ "theme": id.as_str(), "readOnly": loaded.stamp.is_none(), "file": file }))
}

/// `theme.explain`.
pub(super) fn theme_explain(host: &mut dyn Host, params: &Map<String, Value>) -> Result<Value, CommandError> {
    let id = theme_or_shown(host, params)?;
    let prefix = text(params, "role")?.unwrap_or_default().to_owned();
    let scope = scope_of(&Value::Object(params.clone()))?;
    let loaded = host.load(&id)?;
    let theme = loaded.theme();
    let explained = explained_modes(theme, &scope);
    let roles: Vec<Value> = ColorToken::ALL
        .iter()
        .filter(|role| role.path().starts_with(&prefix))
        .map(|&role| {
            let mut row = json!({ "role": role.path() });
            for (mode, explained) in &explained {
                let Some(origin) = explained.color(role) else { continue };
                let source = code::source_code(origin);
                let failing: Vec<Value> = explained
                    .pairs
                    .iter()
                    .filter(|pair| pair.pair.fg == role && !pair.pair.passes())
                    .map(|pair| json!({ "bg": pair.pair.bg.path(), "ratio": round(pair.pair.ratio), "minimum": pair.pair.minimum }))
                    .collect();
                let mut at = json!({ "value": origin.value.to_hex(), "code": source.code, "kind": kind_code(source.kind) });
                if let Some(fg) = source.moved_for {
                    at["movedFor"] = json!(fg.path());
                }
                if !failing.is_empty() {
                    at["failing"] = json!(failing);
                }
                row[code::mode_code(*mode)] = at;
            }
            row
        })
        .collect();
    let seeds: Vec<Value> = Seed::ALL
        .iter()
        .map(|&seed| {
            let mut row = json!({ "seed": code::seed_code(seed), "color": value_json(read(theme, &Key::Seed(seed)).as_ref()) });
            for (mode, _) in &explained {
                if let Some(own) = read(theme, &Key::ModeSeed(*mode, seed)) {
                    row[code::mode_code(*mode)] = value_json(Some(&own));
                }
            }
            let overrides: Vec<&str> = hand_set(theme, seed, None).iter().map(|role| role.path()).collect();
            row["overrides"] = json!(overrides);
            row
        })
        .collect();
    let shape: Map<String, Value> = SHAPE_FIELDS
        .iter()
        .filter_map(|(name, field)| {
            let value = read(theme, &Key::Shape(*field))?;
            Some(((*name).to_owned(), value_json(Some(&value))))
        })
        .collect();
    Ok(json!({
        "theme": id.as_str(),
        "app": scope.app.as_ref().map(|app| app.as_str().to_owned()),
        "contrast": contrast_code(scope.contrast),
        "seeds": seeds,
        "shape": shape,
        "roles": roles,
    }))
}

/// `derived`, `reference` or `override` (a colour set by hand).
fn kind_code(kind: SourceKind) -> &'static str {
    match kind {
        SourceKind::Derived => "derived",
        SourceKind::Reference => "reference",
        SourceKind::ByHand => "override",
    }
}

fn round(ratio: f64) -> f64 {
    (ratio * 100.0).round() / 100.0
}

/// `theme.contrast`.
pub(super) fn theme_contrast(host: &mut dyn Host, params: &Map<String, Value>) -> Result<Value, CommandError> {
    let id = theme_or_shown(host, params)?;
    let scope = scope_of(&Value::Object(params.clone()))?;
    let loaded = host.load(&id)?;
    Ok(json!({
        "theme": id.as_str(),
        "app": scope.app.as_ref().map(|app| app.as_str().to_owned()),
        "contrast": contrast_code(scope.contrast),
        "issues": issue_rows(loaded.theme(), scope.app.as_ref(), &[scope.contrast]),
    }))
}

/// The failing pairs of `theme` as `[{app, contrast, fg, bg, ratio, minimum, modes}]`, each pair once over its modes
/// (density does not change colour). For `app` only, else for the theme itself (`app` null) and then each app section;
/// for each of `contrasts`. `theme.contrast` and `theme.check` both answer in this shape.
pub(super) fn issue_rows(theme: &ThemeDef, app: Option<&AppId>, contrasts: &[Contrast]) -> Vec<Value> {
    let apps: Vec<Option<AppId>> = match app {
        Some(app) => vec![Some(app.clone())],
        None => std::iter::once(None).chain(theme.apps.keys().cloned().map(Some)).collect(),
    };
    let mut rows = Vec::new();
    for app in &apps {
        for &contrast in contrasts {
            let explained = explained_modes(theme, &Scope::new(app.clone(), contrast));
            for group in issue_groups(&borrowed(&explained)) {
                let modes: Vec<&str> = group.checks.iter().map(|(mode, _)| code::mode_code(*mode)).collect();
                rows.push(json!({
                    "app": app.as_ref().map(|app| app.as_str().to_owned()),
                    "contrast": contrast_code(contrast),
                    "fg": group.fg.path(),
                    "bg": group.bg.path(),
                    "ratio": round(group.ratio()),
                    "minimum": group.minimum(),
                    "modes": modes,
                }));
            }
        }
    }
    rows
}

/// `theme.changes`.
pub(super) fn theme_changes(host: &mut dyn Host, params: &Map<String, Value>) -> Result<Value, CommandError> {
    let id = theme_or_shown(host, params)?;
    let loaded = host.load(&id)?;
    let Some(base) = &loaded.base else {
        return Ok(json!({ "theme": id.as_str(), "base": Value::Null, "changes": [] }));
    };
    let changes: Vec<Value> = base_diff(base, loaded.theme())
        .iter()
        .map(|change| json!({ "key": key_code(&change.key), "base": value_json(change.saved.as_ref()), "theme": value_json(change.draft.as_ref()) }))
        .collect();
    Ok(json!({ "theme": id.as_str(), "base": base.id.as_str(), "changes": changes }))
}

/// `theme.check`.
pub(super) fn theme_check(host: &mut dyn Host, params: &Map<String, Value>) -> Result<Value, CommandError> {
    let id = theme_or_shown(host, params)?;
    let loaded = host.load(&id)?;
    let text = format::write(&loaded.file)?;
    let mut report = check_bytes(text.as_bytes());
    report["theme"] = json!(id.as_str());
    Ok(report)
}

/// A theme file's errors, or its unknown keys and its failing contrast pairs for the theme and each of its apps in both
/// contrasts, the pairs in the shape of `theme.contrast`'s `issues`: `{errors: [{path, message}], unknown_keys: [{path,
/// message}], warnings: [{app, contrast, fg, bg, ratio, minimum, modes}]}`.
pub fn check_bytes(bytes: &[u8]) -> Value {
    match format::parse_shared(bytes) {
        Err(errors) => {
            let errors: Vec<Value> = errors.0.iter().map(|e| json!({ "path": e.path_string(), "message": e.message() })).collect();
            json!({ "errors": errors, "unknown_keys": [], "warnings": [] })
        }
        Ok(file) => {
            let unknown: Vec<Value> = file.unknown_keys.iter().map(|k| json!({ "path": k.path_string(), "message": k.message() })).collect();
            json!({
                "errors": [],
                "unknown_keys": unknown,
                "warnings": issue_rows(&file.theme, None, &[Contrast::Standard, Contrast::High]),
            })
        }
    }
}
