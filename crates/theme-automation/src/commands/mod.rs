//! The command registry: every command an agent or script runs, by id, with what it does and the params it takes.
//! The CLI's `commands` and `run`, MCP's `command_list`, `command_run` and `command_batch`, and the window's
//! `engine.execute` all go through [`run`].

mod library;
mod path;
mod read;

use serde_json::{Map, Value, json};

use crate::error::{Code, CommandError};
use crate::host::Host;
use crate::ops::params_object;
use craft_theme::ThemeId;

pub use read::{check_bytes, describe};

/// What a command touches.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Effect {
    /// Reads only.
    Read,
    /// Writes the theme library or the suite choice.
    Library,
    /// Reads or writes a file at a path the params name.
    Path,
}

impl Effect {
    /// `read`, `library` or `path`.
    pub fn as_str(self) -> &'static str {
        match self {
            Effect::Read => "read",
            Effect::Library => "library",
            Effect::Path => "path",
        }
    }
}

type Run = fn(&mut dyn Host, &Map<String, Value>) -> Result<Value, CommandError>;

/// One command.
#[derive(Clone, Copy)]
pub struct CommandSpec {
    /// `<prefix>.<lowerCamel>`. The editor's GUI command ids are snake_case (`theme.export_theme`), so the same action has
    /// two spellings; only `theme.new` is spelled alike.
    pub id: &'static str,
    /// The command in a few words.
    pub title: &'static str,
    /// What it touches.
    pub effect: Effect,
    /// The params it takes, for people and agents: `{theme, ops: [...]}`.
    pub params: &'static str,
    /// The param keys it takes; any other key is refused.
    pub keys: &'static [&'static str],
    run: Run,
}

impl std::fmt::Debug for CommandSpec {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CommandSpec").field("id", &self.id).field("effect", &self.effect).finish()
    }
}

/// Every command, in the order lists show them.
pub const COMMANDS: &[CommandSpec] = &[
    CommandSpec {
        id: "format.describe",
        title: "Seeds, steps, roles, codes and rules",
        effect: Effect::Read,
        params: "{}",
        keys: &[],
        run: read::format_describe,
    },
    CommandSpec {
        id: "format.schema",
        title: "JSON Schema of a theme file",
        effect: Effect::Read,
        params: "{}",
        keys: &[],
        run: read::format_schema,
    },
    CommandSpec { id: "session.info", title: "Route, roots, library grant", effect: Effect::Read, params: "{}", keys: &[], run: read::session_info },
    CommandSpec { id: "library.list", title: "Built-in and library themes", effect: Effect::Read, params: "{}", keys: &[], run: read::library_list },
    CommandSpec {
        id: "theme.show",
        title: "The theme file as written",
        effect: Effect::Read,
        params: "{theme?}",
        keys: &["theme"],
        run: read::theme_show,
    },
    CommandSpec {
        id: "theme.explain",
        title: "Each role's value, source and pairs; each seed's colour and overrides",
        effect: Effect::Read,
        params: "{theme?, app?, contrast?: standard|high (default standard), role?: path prefix}. theme defaults to the theme the window shows (required headless); app defaults to the theme itself",
        keys: &["theme", "app", "contrast", "role"],
        run: read::theme_explain,
    },
    CommandSpec {
        id: "theme.contrast",
        title: "Failing contrast pairs",
        effect: Effect::Read,
        params: "{theme?, app?, contrast?: standard|high (default standard)}. theme defaults to the theme the window shows (required headless). Without app: the theme itself and every app section, each issue carrying its app (null = the theme); with app: that app only. issues: [{app, contrast, fg, bg, ratio, minimum, modes}], each pair once over its modes",
        keys: &["theme", "app", "contrast"],
        run: read::theme_contrast,
    },
    CommandSpec {
        id: "theme.changes",
        title: "Changes since the base theme",
        effect: Effect::Read,
        params: "{theme?}",
        keys: &["theme"],
        run: read::theme_changes,
    },
    CommandSpec {
        id: "theme.check",
        title: "File errors and contrast warnings",
        effect: Effect::Read,
        params: "{theme?}. theme defaults to the theme the window shows (required headless). warnings: the failing pairs of the theme and every app in both contrasts, in theme.contrast's issue shape, each pair once",
        keys: &["theme"],
        run: read::theme_check,
    },
    CommandSpec {
        id: "theme.new",
        title: "New library theme copied from another",
        effect: Effect::Library,
        params: "{base: theme id, name}",
        keys: &["base", "name"],
        run: library::theme_new,
    },
    CommandSpec {
        id: "theme.edit",
        title: "Edit a library theme: ops as one change, one save",
        effect: Effect::Library,
        params: "{theme?, ops: [{seed, color, mode?} | {seed, clear: \"overrides\", mode?} | {role, source: step|role|#hex|follow, mode?, app?, contrast?} | {app, controls: same|distinct} | {shape, value, app?} | {name|author|description|variants|contrastIntent|iconPack|appIcons} | {removeApp} | {revert: \"base\", keys?}]}. theme defaults to the theme the window shows (required headless). Without mode a seed or role op applies to both modes; contrast defaults to standard. A step source (accent-10) is stored as the step's hex colour, because the format has no link to a seed step: the role stops following its seed, and the result lists each such role in `converted: [{role, mode, from, to}]`. A role source (surface.panel) is stored as a link and follows. controls: same|distinct sets how an app's controls take their fill from the theme's",
        keys: &["theme", "ops"],
        run: library::theme_edit,
    },
    CommandSpec {
        id: "theme.fixContrast",
        title: "Contrast fixes; apply writes them",
        effect: Effect::Library,
        params: "{theme?, app?, contrast?: standard|high (default standard), apply?: bool (default false: dry run), includeBreaks?: bool (default false)}. Each fix moves one foreground role to the nearest colour that passes every pair it fails. fixes: the failing pairs it makes pass; left: the failing pairs it leaves failing; breaks: passing pairs it makes fail. A fix with breaks > 0 is not used (and not written by apply) unless includeBreaks is true; `use` says which fixes are. The dry run and apply both report fixes, failing {before, after} and nowFailing (the pairs that fail after the used fixes)",
        keys: &["theme", "app", "contrast", "apply", "includeBreaks"],
        run: library::theme_fix_contrast,
    },
    CommandSpec {
        id: "theme.exportTheme",
        title: "Theme to a .crafttheme file",
        effect: Effect::Path,
        params: "{theme?, path, replace?: bool (default false)}. A relative path resolves against the process working directory in `run`, against the window's agent folder (session.info) on the window route, and against the write root over headless MCP; the result shows the absolute path",
        keys: &["theme", "path", "replace"],
        run: path::theme_export,
    },
    CommandSpec {
        id: "library.import",
        title: "Theme file (.crafttheme or .json) into the library",
        effect: Effect::Path,
        params: "{path, asCopy?: bool (default true)}. A relative path resolves as theme.exportTheme's does (read roots over headless MCP)",
        keys: &["path", "asCopy"],
        run: path::library_import,
    },
    CommandSpec {
        id: "themeWorkspace.use",
        title: "Use a theme in all apps or in one app",
        effect: Effect::Library,
        params: "{theme, app?: app id (default all apps), mode?: light|dark|both (default every mode the theme has)}",
        keys: &["theme", "app", "mode"],
        run: library::use_theme,
    },
    CommandSpec {
        id: "themeWorkspace.showInApps",
        title: "Show or hide a library theme in the apps' theme menus",
        effect: Effect::Library,
        params: "{theme, shown?: bool (default true)}",
        keys: &["theme", "shown"],
        run: library::show_in_apps,
    },
    CommandSpec {
        id: "themeWorkspace.deleteFromLibrary",
        title: "Delete a library theme",
        effect: Effect::Library,
        params: "{theme}",
        keys: &["theme"],
        run: library::delete_from_library,
    },
];

/// The command `id`.
pub fn find(id: &str) -> Option<&'static CommandSpec> {
    COMMANDS.iter().find(|spec| spec.id == id)
}

/// One list row: `{id, title, effect, params}`.
pub fn list_entry(spec: &CommandSpec) -> Value {
    json!({ "id": spec.id, "title": spec.title, "effect": spec.effect.as_str(), "params": spec.params })
}

/// Whether a list row's id or title contains `filter`, ignoring case.
pub fn entry_matches(entry: &Value, filter: &str) -> bool {
    let filter = filter.to_lowercase();
    ["id", "title"].iter().any(|key| entry.get(*key).and_then(Value::as_str).is_some_and(|text| text.to_lowercase().contains(&filter)))
}

/// Runs command `id` with `params` (an object, or null for none) on `host`.
pub fn run(host: &mut dyn Host, id: &str, params: &Value) -> Result<Value, CommandError> {
    let spec = find(id).ok_or_else(|| CommandError::new(Code::NotFound).detail(id.to_owned()))?;
    let params = params_object(params)?;
    if let Some(key) = params.keys().find(|key| !spec.keys.contains(&key.as_str())) {
        return Err(CommandError::invalid(key.clone()).valid(spec.keys));
    }
    (spec.run)(host, &params)
}

/// Runs `steps` (`(id, params)`) in order: `{completed, failed, results}`, where each result is
/// `{id, result}` or `{id, error}`. With `stop_on_error` the first failure ends the run.
pub fn run_batch<'a>(host: &mut dyn Host, steps: impl IntoIterator<Item = (&'a str, &'a Value)>, stop_on_error: bool) -> Value {
    let (mut completed, mut failed, mut results) = (0usize, 0usize, Vec::new());
    for (id, params) in steps {
        match run(host, id, params) {
            Ok(result) => {
                completed += 1;
                results.push(json!({ "id": id, "result": result }));
            }
            Err(error) => {
                failed += 1;
                results.push(json!({ "id": id, "error": error.to_json() }));
                if stop_on_error {
                    break;
                }
            }
        }
    }
    json!({ "completed": completed, "failed": failed, "results": results })
}

/// The text param `key`, if given.
fn text<'a>(params: &'a Map<String, Value>, key: &str) -> Result<Option<&'a str>, CommandError> {
    match params.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => Ok(Some(s)),
        Some(_) => Err(CommandError::invalid(key.to_owned())),
    }
}

/// The bool param `key`; `false` when not given.
fn flag(params: &Map<String, Value>, key: &str) -> Result<bool, CommandError> {
    match params.get(key) {
        None | Some(Value::Null) => Ok(false),
        Some(Value::Bool(b)) => Ok(*b),
        Some(_) => Err(CommandError::invalid(key.to_owned())),
    }
}

/// The theme param `key` as an id.
fn theme_id(params: &Map<String, Value>, key: &str) -> Result<Option<ThemeId>, CommandError> {
    text(params, key)?.map(|id| ThemeId::parse(id).map_err(|_| CommandError::invalid(key.to_owned()))).transpose()
}

/// The `theme` param, else the theme the window shows; headless, the param is required.
fn theme_or_shown(host: &dyn Host, params: &Map<String, Value>) -> Result<ThemeId, CommandError> {
    theme_id(params, "theme")?.or_else(|| host.shown()).ok_or_else(|| CommandError::invalid("theme").next("library.list"))
}
