//! The short codes of a colour's source: `neutral-6`, `surface.panel`, `#3A3A3A`, the text that sets one, and the edits
//! a typed source makes. Every place that shows or takes a source (the editor's panels, the CLI, agents) reads it here.

use crate::derive::{PassMove, Ramps};
use crate::edit::{self, Edit, Key, Modes, RoleWrite, Scope, Seed, Value, role_edit};
use crate::explain::{ColorOrigin, Explained};
use crate::graph::Reached;
use crate::ramp::Mode;
use crate::theme::ThemeDef;
use crate::tokens::{ColorToken, StatusKind};
use crate::values::ColorSource;
use crate::{AppId, Rgba};

/// Whether the app of `scope` sets `token` itself, in either mode: its section holds a pin or a reference for it in the
/// scope's contrast. Always false for all apps.
pub fn app_sets(theme: &ThemeDef, scope: &Scope, token: ColorToken) -> bool {
    scope.app.is_some()
        && [Mode::Light, Mode::Dark].into_iter().any(|mode| matches!(edit::read(theme, &Key::Pin(scope.slot(), mode, token)), Some(Value::Pin(_))))
}

/// The app of `scope` as the layer code of a value it sets: its id, or `None` for all apps.
pub fn app_code(scope: &Scope) -> Option<&str> {
    scope.app.as_ref().map(AppId::as_str)
}

/// The code of a mode: `light` or `dark`.
pub fn mode_code(mode: Mode) -> &'static str {
    match mode {
        Mode::Light => "light",
        Mode::Dark => "dark",
    }
}

/// What the source of a colour is: derived or referenced values follow something, a colour set by hand does not.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SourceKind {
    /// Derived by the role's own rule from a scale step or from other roles; no pin.
    Derived,
    /// Uses another role's value (a reference pin).
    Reference,
    /// A colour pin.
    ByHand,
}

impl SourceKind {
    /// Whether the value follows something: every kind but a colour set by hand.
    pub fn follows(self) -> bool {
        self != SourceKind::ByHand
    }
}

/// A role's source as one code and its kind.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct SourceCode {
    /// `neutral-6`, `surface.panel` or `#3a3a3a`.
    pub code: String,
    /// Derived, referenced or set by hand.
    pub kind: SourceKind,
    /// The foreground the contrast pass moved this role for, when it did.
    pub moved_for: Option<ColorToken>,
}

/// What a typed source means.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SourceInput {
    /// A scale step, `accent-9`.
    Step(Seed, usize),
    /// Another role.
    Role(ColorToken),
    /// A colour set by hand.
    Hex(Rgba),
}

/// The code of a theme in the base notation: `artcraft` for `craft.artcraft`, `studio-ember` for a library theme.
pub fn base_code(id: &str) -> String {
    id.strip_prefix("craft.").unwrap_or(id).to_owned()
}

/// The seed's code: the name of its scale.
pub fn seed_code(seed: Seed) -> &'static str {
    match seed {
        Seed::Neutral => "neutral",
        Seed::Accent => "accent",
        Seed::Good => "good",
        Seed::Warn => "warn",
        Seed::Bad => "bad",
        Seed::Info => "info",
    }
}

/// The code of step `n` (1 to 12) of `seed`'s scale.
pub fn step_code(seed: Seed, n: usize) -> String {
    format!("{}-{n}", seed_code(seed))
}

fn status_seed(kind: StatusKind) -> Seed {
    match kind {
        StatusKind::Good => Seed::Good,
        StatusKind::Warn => Seed::Warn,
        StatusKind::Bad => Seed::Bad,
        StatusKind::Info => Seed::Info,
    }
}

/// The scale step a rule takes, when it takes one directly.
pub fn rule_step(source: ColorSource) -> Option<(Seed, usize)> {
    match source {
        ColorSource::Neutral(n) | ColorSource::Anchored(n) | ColorSource::NeutralAlpha(n, _) | ColorSource::StateVariant { step: n, .. } => {
            Some((Seed::Neutral, n))
        }
        ColorSource::Accent(n) | ColorSource::AccentMix { from: n, .. } => Some((Seed::Accent, n)),
        ColorSource::Status(kind, n) | ColorSource::StatusMix { kind, from: n, .. } => Some((status_seed(kind), n)),
        _ => None,
    }
}

/// The scale step a rule is exactly, with no mix, alpha or state shift: the only rules a role can follow to take that
/// step's colour.
fn single_step(source: ColorSource) -> Option<(Seed, usize)> {
    match source {
        ColorSource::Neutral(_) | ColorSource::Anchored(_) | ColorSource::Accent(_) | ColorSource::Status(..) => rule_step(source),
        _ => None,
    }
}

/// The colour of step `n` of `seed`'s scale in `ramps`.
pub fn step_color(ramps: &Ramps, seed: Seed, n: usize) -> Rgba {
    match seed {
        Seed::Neutral => ramps.neutral.step(n),
        Seed::Accent => ramps.accent.step(n),
        Seed::Good => ramps.status.good.step(n),
        Seed::Warn => ramps.status.warn.step(n),
        Seed::Bad => ramps.status.bad.step(n),
        Seed::Info => ramps.status.info.step(n),
    }
}

/// The role a rule reads, when it reads one rather than a scale step.
fn rule_role(source: ColorSource) -> Option<ColorToken> {
    match source {
        ColorSource::Faded(role, _)
        | ColorSource::Same(role)
        | ColorSource::SolidFrom(role)
        | ColorSource::Follows(role)
        | ColorSource::DisabledSolid(role) => Some(role),
        ColorSource::ShiftedFrom { base, .. } => Some(base),
        ColorSource::Lighting(_) => Some(ColorToken::SurfacePanel),
        ColorSource::OnSolid(solids) => solids.first().copied(),
        _ => None,
    }
}

/// The code of the value `origin`'s rule gives, whatever pin the role holds: the step it takes, the role it reads, or its
/// fixed colour.
pub fn derived_code(origin: &ColorOrigin) -> String {
    // A mix is not its `from` step: `accent-10→11 40%` is 40% of the way from step 10 to step 11.
    if let ColorSource::AccentMix { from, to, t } | ColorSource::StatusMix { from, to, t, .. } = origin.source
        && let Some((seed, _)) = rule_step(origin.source)
    {
        return format!("{}→{to} {}%", step_code(seed, from), (t * 100.0).round());
    }
    if let Some((seed, n)) = rule_step(origin.source) {
        step_code(seed, n)
    } else if let Some(role) = rule_role(origin.source) {
        role.path().to_owned()
    } else {
        origin.derived.to_hex()
    }
}

/// The source code of a role as `origin` explains it.
pub fn source_code(origin: &ColorOrigin) -> SourceCode {
    let moved_for = origin.pass_move.map(|moved| match moved {
        PassMove::Pulled(fg) | PassMove::Relaxed(fg) | PassMove::Solid(fg) => fg,
    });
    let (code, kind) = if let Some(role) = origin.reference {
        (role.path().to_owned(), SourceKind::Reference)
    } else if origin.pin.is_some() {
        (origin.value.to_hex(), SourceKind::ByHand)
    } else {
        (derived_code(origin), SourceKind::Derived)
    };
    SourceCode { code, kind, moved_for }
}

/// What `text` sets: a step code, a role code or a hex colour (`#` optional for six or eight digits); `None` for
/// anything else.
pub fn parse(text: &str) -> Option<SourceInput> {
    let text = text.trim().to_ascii_lowercase();
    if text.is_empty() {
        return None;
    }
    if let Some(role) = ColorToken::ALL.iter().find(|role| role.path() == text) {
        return Some(SourceInput::Role(*role));
    }
    if let Some((name, number)) = text.rsplit_once('-')
        && let Some(seed) = Seed::ALL.iter().find(|seed| seed_code(**seed) == name)
        && let Ok(n) = number.parse::<usize>()
        && (1..=12).contains(&n)
    {
        return Some(SourceInput::Step(*seed, n));
    }
    let digits = text.strip_prefix('#').unwrap_or(&text);
    let hex = if text.starts_with('#') || digits.len() >= 6 { format!("#{digits}") } else { return None };
    Rgba::from_hex(&hex).map(SourceInput::Hex)
}

/// The edits that set `token`'s source to `input` in `scope` and `modes`, with each of those modes explained in `modes_of`:
/// a step is the role's own rule where it is (the pin goes), else the step's colour in that mode's scale; a mode
/// `modes_of` lacks is left alone.
pub fn source_edits(
    theme: &ThemeDef,
    scope: &Scope,
    modes: Modes,
    token: ColorToken,
    input: SourceInput,
    modes_of: &[(Mode, &Explained)],
) -> Vec<Edit> {
    let mut edits: Vec<Edit> = Vec::new();
    for mode in modes.in_theme(theme) {
        let write = match input {
            SourceInput::Hex(color) => RoleWrite::Color(color),
            SourceInput::Role(target) => RoleWrite::Reference(target),
            SourceInput::Step(seed, n) => {
                let Some((_, explained)) = modes_of.iter().find(|(shown, _)| *shown == mode) else { continue };
                let Some(origin) = explained.color(token) else { continue };
                if single_step(origin.source) == Some((seed, n)) {
                    RoleWrite::Follow
                } else {
                    RoleWrite::Color(step_color(&explained.ramps, seed, n))
                }
            }
        };
        edits.extend(role_edit(theme, scope, Modes::One(mode), token, write));
    }
    edits
}

/// How a seed reaches a role: the scale step the role takes (`accent-9`), or the role it follows (`via accent.indicator`).
pub fn reached_code(seed: Seed, reached: Reached) -> String {
    match reached {
        Reached::Step(n) => step_code(seed, n),
        Reached::Through(role) => format!("via {}", role.path()),
    }
}

/// The code of a role the contrast pass moved: `neutral-8→9`, the step its rule names and the step nearest its final
/// value in the same scale (an anchored role compares with its anchored steps). `None` when the role was not moved or its
/// rule names no scale step.
pub fn moved_code(origin: &ColorOrigin, ramps: &Ramps) -> Option<String> {
    origin.contrast_move?;
    let (seed, from) = rule_step(origin.source)?;
    let step = |n: usize| match origin.anchoring.as_ref() {
        Some(anchoring) => anchoring.steps.step(n),
        None => step_color(ramps, seed, n),
    };
    let to = (1..=12usize).min_by_key(|n| distance(step(*n), origin.value))?;
    Some(if to == from { step_code(seed, from) } else { format!("{}→{to}", step_code(seed, from)) })
}

fn distance(a: Rgba, b: Rgba) -> u32 {
    a.0.iter().zip(b.0.iter()).map(|(x, y)| u32::from(x.abs_diff(*y))).sum()
}
