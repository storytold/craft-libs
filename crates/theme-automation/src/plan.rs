//! The one edit path: a command's ops become the edits the editor's panels make, through the same craft-theme
//! functions (`seed_edit`, `code::source_edits`, `role_edit`, `shape_edit`, `seed_overrides`, `base_diff`,
//! `report::fixes`/`fix_edits`). The window host commits a [`Planned`] as the editor's own undo step
//! (`SessionEdit::set` for [`Step::Set`], `SessionEdit::revert_changes` for [`Step::Revert`]); the headless host
//! applies it and saves.

use craft_theme::code::{self, SourceInput};
use craft_theme::edit::{self, Change, Edit, Modes, PinSlot, RoleWrite, Scope, Seed, apply_all, revert_changes};
use craft_theme::format::FormatErrors;
use craft_theme::graph::DependencyGraph;
use craft_theme::report::{self, Fix};
use craft_theme::{AppId, Appearance, ColorToken, Contrast, Explained, Mode, Size, TextSize, ThemeDef, explain};
use serde_json::Value;

use crate::error::{Code, CommandError};
use crate::host::Loaded;
use crate::ops::{Op, Source, key_code, parse_contrast};

/// One change to a theme, as one undo step and one save.
#[derive(Clone, Debug, PartialEq)]
pub enum Step {
    /// Edits applied in order and validated together.
    Set(Vec<Edit>),
    /// Values set back to the ones the changes hold as saved: a seed's overrides, the changes since the base.
    Revert(Vec<Change>),
}

/// A command's change and the name of its undo step.
#[derive(Clone, Debug, PartialEq)]
pub struct Planned {
    /// The undo step's name.
    pub label: String,
    /// The change.
    pub step: Step,
}

impl Planned {
    /// `theme` with the change applied and validated.
    pub fn apply(&self, theme: &ThemeDef) -> Result<ThemeDef, FormatErrors> {
        match &self.step {
            Step::Set(edits) => apply_all(theme, edits),
            Step::Revert(changes) => revert_changes(theme, changes),
        }
    }

    /// Whether the change writes nothing.
    pub fn is_empty(&self) -> bool {
        match &self.step {
            Step::Set(edits) => edits.is_empty(),
            Step::Revert(changes) => changes.is_empty(),
        }
    }
}

/// The change command `id` with `params` makes to `loaded`: `theme.edit` (its `ops`) or `theme.fixContrast` (every
/// proposal, in its `app` and `contrast` scope). Other params are the command's to check.
pub fn plan(id: &str, params: &Value, loaded: &Loaded) -> Result<Planned, CommandError> {
    match id {
        "theme.edit" => plan_ops(params.get("ops"), loaded.theme(), loaded.base.as_ref()),
        "theme.fixContrast" => {
            let scope = scope_of(params)?;
            let theme = loaded.theme();
            let used = report::default_fixes(&fix_proposals(theme, &scope), include_breaks(params)?);
            Ok(fix_planned(theme, &scope, &used))
        }
        _ => Err(CommandError::new(Code::NotFound).detail(id.to_owned())),
    }
}

/// The `app` and `contrast` params as the scope edits write.
pub(crate) fn scope_of(params: &Value) -> Result<Scope, CommandError> {
    let app = match params.get("app") {
        None | Some(Value::Null) => None,
        Some(Value::String(app)) => Some(AppId::parse(app).map_err(|_| CommandError::invalid("app"))?),
        Some(_) => return Err(CommandError::invalid("app")),
    };
    let contrast = match params.get("contrast") {
        None | Some(Value::Null) => Contrast::Standard,
        Some(Value::String(c)) => parse_contrast(c).ok_or_else(|| CommandError::invalid("contrast").valid(&crate::ops::CONTRAST_CODES))?,
        Some(_) => return Err(CommandError::invalid("contrast")),
    };
    Ok(Scope::new(app, contrast))
}

/// `theme` explained in each mode it has, for `scope`'s app and contrast, as the editor's panels explain it.
pub fn explained_modes(theme: &ThemeDef, scope: &Scope) -> Vec<(Mode, Explained)> {
    Modes::Linked
        .in_theme(theme)
        .into_iter()
        .map(|mode| {
            let appearance =
                Appearance { mode, contrast: scope.contrast, size: Size::default(), text_size: TextSize::default(), reduced_motion: false };
            (mode, explain(theme, appearance, scope.app.as_ref()))
        })
        .collect()
}

/// The pairs `(mode, &explained)` the report functions take.
pub fn borrowed(modes: &[(Mode, Explained)]) -> Vec<(Mode, &Explained)> {
    modes.iter().map(|(mode, explained)| (*mode, explained)).collect()
}

/// The Fix Contrast proposals for `theme` in `scope`, each counted (what it fixes, leaves and breaks) as the dialog shows
/// them.
pub fn fix_proposals(theme: &ThemeDef, scope: &Scope) -> Vec<Fix> {
    let explained = explained_modes(theme, scope);
    let modes = borrowed(&explained);
    let groups = report::issue_groups(&modes);
    let appearance =
        Appearance { mode: Mode::Light, contrast: scope.contrast, size: Size::default(), text_size: TextSize::default(), reduced_motion: false };
    report::counted_fixes(theme, scope, appearance, &craft_theme::AppSizes::default(), &modes, &groups)
}

/// The change that writes `used` (some of `fix_proposals`) in `scope`.
pub fn fix_planned(theme: &ThemeDef, scope: &Scope, used: &[Fix]) -> Planned {
    Planned { label: "Fix Contrast".to_owned(), step: Step::Set(report::fix_edits(theme, scope, used)) }
}

/// The `includeBreaks` param: whether `theme.fixContrast` also writes fixes that break a passing pair (default no).
pub(crate) fn include_breaks(params: &Value) -> Result<bool, CommandError> {
    match params.get("includeBreaks") {
        None | Some(Value::Null) => Ok(false),
        Some(Value::Bool(b)) => Ok(*b),
        Some(_) => Err(CommandError::invalid("includeBreaks")),
    }
}

fn plan_ops(ops: Option<&Value>, theme: &ThemeDef, base: Option<&ThemeDef>) -> Result<Planned, CommandError> {
    let Some(Value::Array(ops)) = ops else { return Err(CommandError::invalid("ops")) };
    if ops.is_empty() {
        return Err(CommandError::invalid("ops"));
    }
    let ops: Vec<Op> = ops.iter().enumerate().map(|(i, op)| Op::parse(op, &format!("ops[{i}]"))).collect::<Result<_, _>>()?;
    if ops.len() > 1
        && let Some(at) = ops.iter().position(Op::is_revert)
    {
        // A separate `theme.edit` call, which is how both routes run it.
        let name = if matches!(ops[at], Op::ClearOverrides { .. }) { "seed-clear" } else { "revert" };
        return Err(CommandError::invalid(format!("ops[{at}]: {name}-alone")).next("theme.edit"));
    }
    let label = label(&ops);
    if let [op] = ops.as_slice()
        && op.is_revert()
    {
        return Ok(Planned { label, step: Step::Revert(revert(op, theme, base)?) });
    }
    // Each op is built on the theme the ops before it made, as each panel edit is built on the draft it sees: a seed
    // set first moves the steps a role op then takes.
    let mut running = theme.clone();
    let mut edits = Vec::new();
    for (i, op) in ops.iter().enumerate() {
        let made = edits_of(op, &running);
        running = apply_all(&running, &made).map_err(|e| CommandError::invalid(format!("ops[{i}]: {e}")))?;
        edits.extend(made);
    }
    Ok(Planned { label, step: Step::Set(edits) })
}

/// The edits of one op that writes values, built on `theme`.
fn edits_of(op: &Op, theme: &ThemeDef) -> Vec<Edit> {
    let modes_of = |mode: Option<Mode>| mode.map_or(Modes::Linked, Modes::One);
    match op {
        Op::Seed { seed, color, mode } => edit::seed_edit(theme, modes_of(*mode), *seed, *color),
        Op::Role { role, source, mode, app, contrast } => {
            let scope = Scope::new(app.clone(), *contrast);
            match source {
                Source::Follow => edit::role_edit(theme, &scope, modes_of(*mode), *role, RoleWrite::Follow),
                Source::Input(input) => {
                    // Only a step reads the explained modes; a role or a hex colour writes the same in every mode.
                    let explained = match input {
                        SourceInput::Step(..) => explained_modes(theme, &scope),
                        SourceInput::Role(_) | SourceInput::Hex(_) => Vec::new(),
                    };
                    code::source_edits(theme, &scope, modes_of(*mode), *role, *input, &borrowed(&explained))
                }
            }
        }
        Op::Controls { app, controls } => vec![Edit::SetAppControls { app: app.clone(), controls: *controls }],
        Op::Shape { value, app } => vec![edit::shape_edit(app.as_ref(), *value)],
        Op::Meta(meta) => vec![Edit::SetMeta(meta.clone())],
        Op::RemoveApp(app) => vec![Edit::RemoveApp(app.clone())],
        Op::ClearOverrides { .. } | Op::RevertToBase { .. } => Vec::new(),
    }
}

/// The step-code sources of `theme.edit`'s ops that were written as a fixed colour: `[{role, mode, from, to}]`, `from` the
/// step code (`accent-10`) and `to` the hex colour stored. The format has no link to a seed step, so the role stops
/// following its seed; the editor's step picker writes the same pin through the same function (`code::source_edits`).
pub fn converted_steps(ops: Option<&Value>, theme: &ThemeDef) -> Vec<Value> {
    let Some(Value::Array(ops)) = ops else { return Vec::new() };
    let mut running = theme.clone();
    let mut converted = Vec::new();
    for (i, op) in ops.iter().enumerate() {
        let Ok(op) = Op::parse(op, &format!("ops[{i}]")) else { return converted };
        let made = edits_of(&op, &running);
        if let Op::Role { role, source: Source::Input(SourceInput::Step(seed, n)), .. } = &op {
            for edit in &made {
                if let Edit::SetPin { mode, token, color, .. } = edit
                    && token == role
                {
                    converted.push(serde_json::json!({
                        "role": role.path(),
                        "mode": code::mode_code(*mode),
                        "from": code::step_code(*seed, *n),
                        "to": color.to_hex(),
                    }));
                }
            }
        }
        match apply_all(&running, &made) {
            Ok(next) => running = next,
            Err(_) => return converted,
        }
    }
    converted
}

/// The roles set by hand under `seed` in the mode an edit is made in (`mode`, else light), in the theme's own pins:
/// the Basics panel's overrides of a seed, which its row counts and a clear sets back.
pub fn hand_set(theme: &ThemeDef, seed: Seed, mode: Option<Mode>) -> Vec<ColorToken> {
    let shown = theme.variants.mode_for(mode.unwrap_or(Mode::Light));
    let explained = explained_modes(theme, &Scope::new(None, Contrast::Standard));
    explained
        .iter()
        .find(|(m, _)| *m == shown)
        .map(|(_, explained)| DependencyGraph::from_explained(explained).hand_set_under(seed))
        .unwrap_or_default()
}

/// The seeds `theme.edit`'s ops touch (a colour or a clear), each with the mode the op names.
pub fn touched_seeds(ops: Option<&Value>) -> Vec<(Seed, Option<Mode>)> {
    let Some(Value::Array(ops)) = ops else { return Vec::new() };
    let mut seeds: Vec<(Seed, Option<Mode>)> = Vec::new();
    for (i, op) in ops.iter().enumerate() {
        if let Ok(Op::Seed { seed, mode, .. } | Op::ClearOverrides { seed, mode }) = Op::parse(op, &format!("ops[{i}]"))
            && !seeds.contains(&(seed, mode))
        {
            seeds.push((seed, mode));
        }
    }
    seeds
}

/// The changes a seed clear or a revert to base sets back.
fn revert(op: &Op, theme: &ThemeDef, base: Option<&ThemeDef>) -> Result<Vec<Change>, CommandError> {
    match op {
        Op::ClearOverrides { seed, mode } => {
            let roles = hand_set(theme, *seed, *mode);
            let modes = mode.map_or(Modes::Linked, Modes::One);
            Ok(edit::seed_overrides(theme, &PinSlot::theme(), modes, &roles))
        }
        Op::RevertToBase { keys } => {
            let base = base.ok_or_else(|| CommandError::new(Code::NotFound).detail("based_on"))?;
            let mut changes = edit::base_diff(base, theme);
            if let Some(keys) = keys {
                changes.retain(|change| keys.contains(&key_code(&change.key)));
            }
            Ok(changes)
        }
        _ => Ok(Vec::new()),
    }
}

/// The undo step's name: the op's subject for one op, else the command.
fn label(ops: &[Op]) -> String {
    match ops {
        [Op::Seed { seed, .. }] => format!("{} seed", code::seed_code(*seed)),
        [Op::ClearOverrides { seed, .. }] => format!("Clear {} overrides", code::seed_code(*seed)),
        [Op::Role { role, .. }] => role.path().to_owned(),
        [Op::Controls { .. }] => "Controls".to_owned(),
        [Op::Shape { .. }] => "Shape".to_owned(),
        [Op::Meta(_)] => "Theme Info".to_owned(),
        [Op::RemoveApp(_)] => "Remove App Values".to_owned(),
        [Op::RevertToBase { .. }] => "Revert all changes since base".to_owned(),
        _ => "theme.edit".to_owned(),
    }
}
