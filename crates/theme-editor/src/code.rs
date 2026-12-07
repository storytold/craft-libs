//! The short codes of a colour's source: `neutral-6`, `surface.panel`, `#3A3A3A`, and the text that sets one. Every
//! panel that shows a source (Roles rows, the Inspector's source field and From chain) formats it here.

use crate::scope::{Modes, Scope};
use craft_behavior::IconId;
use craft_theme::edit::{self, Key, Seed, Value};
use craft_theme::{ColorOrigin, ColorSource, ColorToken, Mode, PassMove, Ramps, Rgba, StatusKind, ThemeDef};
use craft_ui::contract::{Gap, Props as _, Show as _, ShowContainer as _};
use craft_ui::display::Icon;
use craft_ui::layout_components::Row;
use craft_ui::list::ListRow;
use craft_ui::runtime::env::Label;

/// Whether the app of `scope` sets `token` itself, in either mode: its section holds a pin or a reference for it in the
/// scope's contrast. Always false for all apps.
pub fn app_sets(theme: &ThemeDef, scope: &Scope, token: ColorToken) -> bool {
    scope.app.is_some()
        && [Mode::Light, Mode::Dark].into_iter().any(|mode| matches!(edit::read(theme, &Key::Pin(scope.slot(), mode, token)), Some(Value::Pin(_))))
}

/// The app of `scope` as the layer code of a value it sets: its id, or `None` for all apps.
pub fn app_code(scope: &Scope) -> Option<&str> {
    scope.app.as_ref().map(craft_theme::AppId::as_str)
}

/// What the source of a colour is, which decides its icon: link for a derived or referenced value, broken link for one
/// set by hand.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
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
    /// Which icon the code gets.
    pub kind: SourceKind,
    /// The foreground the contrast pass moved this role for, when it did (shown as ◐).
    pub moved_for: Option<ColorToken>,
}

/// What a typed source means.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum SourceInput {
    /// A scale step, `accent-9`.
    Step(Seed, usize),
    /// Another role.
    Role(ColorToken),
    /// A colour set by hand.
    Hex(Rgba),
}

/// The code of a theme in the base notation: `artcraft` for `craft.artcraft`, `studio-ember` for a library theme. Shown
/// after [`Mark::Base`].
pub fn base_code(id: &str) -> String {
    id.strip_prefix("craft.").unwrap_or(id).to_owned()
}

/// A mark before a code: what the code is about, as a catalog icon.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Mark {
    /// The light mode.
    Light,
    /// The dark mode.
    Dark,
    /// The high-contrast layer.
    HighContrast,
    /// The theme a theme is based on.
    Base,
    /// A value changed since saved.
    Changed,
    /// A contrast issue.
    Issue,
    /// A role the contrast pass moved.
    Moved,
    /// The places of a role in the preview.
    Seen,
    /// A role a seed or the picked part drives.
    Driven,
    /// An app icon replaced by the set.
    Replaced,
    /// An app icon generated from a master.
    Generated,
    /// A contrast pair that passes.
    Passes,
    /// A contrast pair that fails.
    Fails,
}

impl Mark {
    /// The catalog icon of the mark.
    pub fn icon(self) -> IconId {
        IconId::new(self.icon_name())
    }

    /// The catalog name of the mark's icon.
    pub fn icon_name(self) -> &'static str {
        match self {
            Mark::Light => "sun",
            Mark::Dark => "moon",
            Mark::HighContrast => "contrast",
            Mark::Base => "layers",
            Mark::Changed | Mark::Replaced => "circle_filled",
            Mark::Issue => "warning",
            Mark::Moved => "wand",
            Mark::Seen => "eye",
            Mark::Driven => "diamond",
            Mark::Generated => "settings",
            Mark::Passes => "check",
            Mark::Fails => "x_circle",
        }
    }

    /// The mark's name: its tooltip and accessible name.
    pub fn word(self) -> &'static str {
        match self {
            Mark::Light => "light",
            Mark::Dark => "dark",
            Mark::HighContrast => "high contrast",
            Mark::Base => "based on",
            Mark::Changed => "changed",
            Mark::Issue => "contrast issue",
            Mark::Moved => "moved by the contrast pass",
            Mark::Seen => "places in the preview",
            Mark::Driven => "driven",
            Mark::Replaced => "replaced",
            Mark::Generated => "generated",
            Mark::Passes => "passes",
            Mark::Fails => "fails",
        }
    }

    /// The mark of `mode`.
    pub fn of_mode(mode: Mode) -> Mark {
        if mode == Mode::Light { Mark::Light } else { Mark::Dark }
    }

    /// Shows the icon of the mark with its name as the tooltip.
    pub fn show(self, ui: &mut egui::Ui) {
        Icon::new(self.icon().into()).tooltip(self.word()).show(ui);
    }
}

/// The marks of the modes a [`Modes`] value writes: both for linked modes.
pub fn modes_marks(modes: Modes) -> Vec<Mark> {
    match modes {
        Modes::Linked => vec![Mark::Light, Mark::Dark],
        Modes::One(mode) => vec![Mark::of_mode(mode)],
    }
}

/// A code with the marks before it: `sun accent`, `layers artcraft`. Panels show a code through it, so no glyph a font
/// may lack stands in a label.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct Coded {
    /// The marks, in order.
    pub marks: Vec<Mark>,
    /// The code.
    pub text: String,
}

impl Coded {
    /// `text` with `marks` before it.
    pub fn new(marks: impl IntoIterator<Item = Mark>, text: impl Into<String>) -> Self {
        Coded { marks: marks.into_iter().collect(), text: text.into() }
    }

    /// Shows the marks and the code in a row.
    pub fn show(&self, ui: &mut egui::Ui) {
        Row::new().gap(Gap::Tight).show(ui, |ui, _| {
            for mark in &self.marks {
                mark.show(ui);
            }
            craft_ui::display::Text::new(self.text.clone()).show(ui);
        });
    }

    /// `row` with the marks as trailing icons.
    pub fn on_row(&self, mut row: ListRow<'static>) -> ListRow<'static> {
        for mark in &self.marks {
            row = row.trailing_icon(mark.icon(), Label::from(mark.word()));
        }
        row
    }

    /// The code in words, marks first: `light accent`. Names, labels of undo steps and tests read it.
    pub fn words(&self) -> String {
        self.marks.iter().map(|mark| mark.word()).chain(std::iter::once(self.text.as_str())).collect::<Vec<_>>().join(" ")
    }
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

/// The colour of step `n` of `seed`'s scale in `ramps`.
pub fn step_color(ramps: &Ramps, seed: Seed, n: usize) -> Rgba {
    match seed {
        Seed::Neutral => ramps.neutral.step(n),
        Seed::Accent => ramps.accent.step(n),
        Seed::Good => ramps.status.good.step(n),
        Seed::Warn => ramps.status.warn.step(n),
        Seed::Bad => ramps.status.bad.step(n),
        _ => ramps.status.info.step(n),
    }
}

/// The role a rule reads, when it reads one rather than a scale step.
fn rule_role(source: ColorSource) -> Option<ColorToken> {
    match source {
        ColorSource::Faded(role, _) | ColorSource::Same(role) | ColorSource::SolidFrom(role) => Some(role),
        ColorSource::ShiftedFrom { base, .. } => Some(base),
        ColorSource::Lighting(_) => Some(ColorToken::SurfacePanel),
        ColorSource::OnSolid(solids) => solids.first().copied(),
        _ => None,
    }
}

/// The code of the value `origin`'s rule gives, whatever pin the role holds: the step it takes, the role it reads, or its
/// fixed colour.
pub fn derived_code(origin: &ColorOrigin) -> String {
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
        _ => origin.token,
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

// Below: added by the Roles panel.

/// How a seed reaches a role: the scale step the role takes (`accent-9`), or the role it follows (`via accent.solid`).
pub fn reached_code(seed: Seed, reached: craft_theme::graph::Reached) -> String {
    match reached {
        craft_theme::graph::Reached::Step(n) => step_code(seed, n),
        craft_theme::graph::Reached::Through(role) => format!("via {}", role.path()),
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
