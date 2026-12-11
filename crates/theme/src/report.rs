//! The contrast sweep over every appearance of a theme, shared by the `craft-theme` CLI and the
//! Theme workspace's Problems panel; the failing pairs of a theme's modes grouped by pair ([`issue_groups`]), and the
//! nearest passing colour for each failing foreground ([`fixes`], [`counted_fixes`], [`fix_edits`]).

use crate::code::mode_code;
use crate::edit::{Edit, Modes, RoleWrite, Scope, apply_all, role_edit};
use crate::{
    AppId, AppSizes, Appearance, ColorToken, Contrast, ContrastCheck, Explained, Mode, Rgba, Size, TextSize, ThemeDef, Variants, contrast_ratio,
    ensure_contrast, explain_sized, resolve,
};
use std::collections::HashSet;

/// The resolve warnings of one appearance of a theme, for the theme itself or one of its apps.
#[derive(Clone, Debug)]
pub struct AppearanceReport {
    /// The app the sweep resolved for; `None` for the theme itself.
    pub app: Option<AppId>,
    /// Text size is the default and reduced motion is off.
    pub appearance: Appearance,
    /// The contrast checks that failed in this appearance.
    pub warnings: Vec<ContrastCheck>,
}

impl AppearanceReport {
    /// `"<app>: light/high/compact"`, without the app prefix for the theme itself.
    pub fn label(&self) -> String {
        let a = &self.appearance;
        format!(
            "{}{}/{}/{}",
            self.app.as_ref().map_or(String::new(), |app| format!("{app}: ")),
            if a.mode == Mode::Light { "light" } else { "dark" },
            if a.contrast == Contrast::High { "high" } else { "standard" },
            if a.size == Size::Compact { "compact" } else { "comfortable" },
        )
    }
}

/// [`AppearanceReport`]s in sweep order: the theme itself, then each app; within each, modes the
/// theme has, then contrast (standard, high), then size (compact, comfortable).
#[derive(Clone, Debug, Default)]
pub struct ContrastReport {
    /// One report per appearance, in sweep order.
    pub appearances: Vec<AppearanceReport>,
}

impl ContrastReport {
    /// Iterates over the appearances in sweep order.
    pub fn iter(&self) -> std::slice::Iter<'_, AppearanceReport> {
        self.appearances.iter()
    }

    /// The report of one appearance; `None` when the theme lacks that mode or app.
    pub fn for_appearance(&self, app: Option<&AppId>, mode: Mode, contrast: Contrast, size: Size) -> Option<&AppearanceReport> {
        self.appearances
            .iter()
            .find(|r| r.app.as_ref() == app && r.appearance.mode == mode && r.appearance.contrast == contrast && r.appearance.size == size)
    }

    /// The number of warnings over all appearances.
    pub fn warning_count(&self) -> usize {
        self.appearances.iter().map(|r| r.warnings.len()).sum()
    }
}

impl<'a> IntoIterator for &'a ContrastReport {
    type Item = &'a AppearanceReport;
    type IntoIter = std::slice::Iter<'a, AppearanceReport>;

    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}

/// Resolves `theme` for `app` (the theme itself for `None`) in one appearance and collects the warnings.
pub fn appearance_report(theme: &ThemeDef, app: Option<&AppId>, mode: Mode, contrast: Contrast, size: Size) -> AppearanceReport {
    let appearance = Appearance { mode, contrast, size, text_size: TextSize::Small, reduced_motion: false };
    let warnings = resolve(theme, appearance, app).warnings;
    AppearanceReport { app: app.cloned(), appearance, warnings }
}

/// Resolves `theme` for every app × mode it has × contrast × size and collects the warnings.
///
/// This calls [`resolve`] `(1 + apps) × modes × 4` times; the caller schedules that cost.
pub fn contrast_report(theme: &ThemeDef) -> ContrastReport {
    let modes: &[Mode] = match theme.variants {
        Variants::Both => &[Mode::Light, Mode::Dark],
        Variants::LightOnly => &[Mode::Light],
        Variants::DarkOnly => &[Mode::Dark],
    };
    let apps = std::iter::once(None).chain(theme.apps.keys().map(Some));
    let mut appearances = Vec::new();
    for app in apps {
        for &mode in modes {
            for contrast in [Contrast::Standard, Contrast::High] {
                for size in [Size::Compact, Size::Comfortable] {
                    appearances.push(appearance_report(theme, app, mode, contrast, size));
                }
            }
        }
    }
    ContrastReport { appearances }
}

/// One failing pair across a theme's modes: the same foreground on the same background, in each mode that falls short.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct IssueGroup {
    /// The foreground role.
    pub fg: ColorToken,
    /// The background role.
    pub bg: ColorToken,
    /// The check in each mode the pair fails in.
    pub checks: Vec<(Mode, ContrastCheck)>,
}

impl IssueGroup {
    /// The lowest ratio over the modes.
    pub fn ratio(&self) -> f64 {
        self.checks.iter().map(|(_, check)| check.ratio).fold(f64::INFINITY, f64::min)
    }

    /// The highest minimum over the modes.
    pub fn minimum(&self) -> f64 {
        self.checks.iter().map(|(_, check)| check.minimum).fold(0.0, f64::max)
    }

    /// The modes it fails in as codes: `light dark`.
    pub fn modes(&self) -> String {
        self.checks.iter().map(|(mode, _)| mode_code(*mode)).collect::<Vec<_>>().join(" ")
    }

    /// The pair as the report shows it: `fg / bg  3.9 < 4.5  modes  places`.
    pub fn words(&self, places: Option<u32>) -> String {
        let at = places.map_or(String::new(), |places| format!("  {places}"));
        format!("{} / {}  {:.1} < {:.1}  {}{at}", self.fg.path(), self.bg.path(), self.ratio(), self.minimum(), self.modes())
    }
}

/// The failing pairs of the explained `modes`, each pair once with the modes it fails in.
pub fn issue_groups(modes: &[(Mode, &Explained)]) -> Vec<IssueGroup> {
    let mut groups: Vec<IssueGroup> = Vec::new();
    for (mode, explained) in modes {
        for check in &explained.resolved.warnings {
            match groups.iter_mut().find(|group| (group.fg, group.bg) == (check.fg, check.bg)) {
                Some(group) => group.checks.push((*mode, *check)),
                None => groups.push(IssueGroup { fg: check.fg, bg: check.bg, checks: vec![(*mode, *check)] }),
            }
        }
    }
    groups
}

/// The failing pairs of `theme` for `app` in every mode it has at `contrast`, one line each (the editor's Copy Report).
pub fn issues_text(theme: &ThemeDef, app: Option<&AppId>, sizes: &AppSizes, contrast: Contrast) -> String {
    let explained: Vec<(Mode, Explained)> = Modes::Linked
        .in_theme(theme)
        .into_iter()
        .map(|mode| {
            let appearance = Appearance { mode, contrast, size: Size::default(), text_size: TextSize::default(), reduced_motion: false };
            (mode, explain_sized(theme, appearance, app, sizes))
        })
        .collect();
    let modes: Vec<(Mode, &Explained)> = explained.iter().map(|(mode, explained)| (*mode, explained)).collect();
    issue_groups(&modes).iter().map(|group| group.words(None)).collect::<Vec<_>>().join("\n")
}

/// The most rounds over a foreground's failing pairs in one mode: a move for one background can undo another's.
const ROUNDS: usize = 4;

/// The proposal for one foreground role: its colour in each mode it fails in, before and after.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct Fix {
    /// The foreground role.
    pub fg: ColorToken,
    /// Each mode the foreground fails in, with its colour now and the proposed one.
    pub modes: Vec<(Mode, Rgba, Rgba)>,
    /// The failing pairs with this foreground that pass after the fix.
    pub fixes: usize,
    /// The failing pairs with this foreground that still fail after the fix.
    pub left: usize,
    /// The pairs that pass now and fail after the fix, in any mode.
    pub breaks: usize,
}

impl Fix {
    /// Whether the fix breaks no pair that passes now. The editor's dialog starts with the rest unchecked, and
    /// `theme.fixContrast` skips them unless asked.
    pub fn is_safe(&self) -> bool {
        self.breaks == 0
    }
}

/// The fixes that are written by default: those that break no passing pair, or all of them with `include_breaks`.
/// The editor and `theme.fixContrast` both choose with this one function.
pub fn default_fixes(fixes: &[Fix], include_breaks: bool) -> Vec<Fix> {
    fixes.iter().filter(|fix| include_breaks || fix.is_safe()).cloned().collect()
}

/// One proposal per foreground of `groups`: in each of the explained `modes` the foreground fails in, the nearest colour
/// that meets every minimum it fails there. `fixes` counts the foreground's failing pairs; `left` and `breaks` are 0
/// until [`counted_fixes`] counts them.
pub fn fixes(modes: &[(Mode, &Explained)], groups: &[IssueGroup]) -> Vec<Fix> {
    let mut fixes: Vec<Fix> = Vec::new();
    for group in groups {
        if fixes.iter().any(|fix| fix.fg == group.fg) {
            continue;
        }
        let same: Vec<&IssueGroup> = groups.iter().filter(|other| other.fg == group.fg).collect();
        let colors = modes
            .iter()
            .filter_map(|(mode, explained)| {
                let tokens = &explained.resolved.tokens;
                let old = tokens.color(group.fg);
                let mut color = old.with_alpha(255);
                let checks: Vec<_> =
                    same.iter().flat_map(|group| group.checks.iter()).filter(|(failing, _)| failing == mode).map(|(_, check)| check).collect();
                for _ in 0..ROUNDS {
                    let mut moved = false;
                    for check in &checks {
                        let bg = tokens.color(check.bg).with_alpha(255);
                        if contrast_ratio(color, bg) < check.minimum {
                            color = ensure_contrast(color, bg, check.minimum);
                            moved = true;
                        }
                    }
                    if !moved {
                        break;
                    }
                }
                (!checks.is_empty()).then_some((*mode, old, color))
            })
            .collect();
        fixes.push(Fix { fg: group.fg, modes: colors, fixes: same.len(), left: 0, breaks: 0 });
    }
    fixes
}

/// [`fixes`] with what each does counted: each proposal applied alone to a copy of `theme` in `scope` and explained
/// again in every mode of `modes`, in `appearance` (its mode replaced) for the scope's app with `sizes`.
pub fn counted_fixes(
    theme: &ThemeDef,
    scope: &Scope,
    appearance: Appearance,
    sizes: &AppSizes,
    modes: &[(Mode, &Explained)],
    groups: &[IssueGroup],
) -> Vec<Fix> {
    let failing: HashSet<(Mode, ColorToken, ColorToken)> =
        groups.iter().flat_map(|group| group.checks.iter().map(|(mode, check)| (*mode, check.fg, check.bg))).collect();
    let mut fixes = fixes(modes, groups);
    for fix in &mut fixes {
        let Ok(fixed) = apply_all(theme, &fix_edits(theme, scope, std::slice::from_ref(fix))) else { continue };
        let results: Vec<_> = modes
            .iter()
            .map(|(mode, _)| {
                let appearance = Appearance { mode: *mode, ..appearance };
                (*mode, explain_sized(&fixed, appearance, scope.app.as_ref(), sizes))
            })
            .collect();
        fix.breaks = results
            .iter()
            .map(|(mode, explained)| explained.resolved.warnings.iter().filter(|check| !failing.contains(&(*mode, check.fg, check.bg))).count())
            .sum();
        // A pair counts as left when it still fails in any mode, as the issue groups count a pair once.
        let pairs: Vec<&IssueGroup> = groups.iter().filter(|group| group.fg == fix.fg).collect();
        fix.left = pairs
            .iter()
            .filter(|group| {
                results.iter().any(|(_, explained)| explained.resolved.warnings.iter().any(|check| check.fg == group.fg && check.bg == group.bg))
            })
            .count();
        fix.fixes = pairs.len() - fix.left;
    }
    fixes
}

/// The edits that write `fixes` in `scope`: each foreground's proposed colour set by hand in each mode it fails in.
pub fn fix_edits(theme: &ThemeDef, scope: &Scope, fixes: &[Fix]) -> Vec<Edit> {
    fixes
        .iter()
        .flat_map(|fix| fix.modes.iter().flat_map(move |&(mode, _, new)| role_edit(theme, scope, Modes::One(mode), fix.fg, RoleWrite::Color(new))))
        .collect()
}
