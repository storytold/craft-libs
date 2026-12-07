//! Fixing contrast: the nearest passing colour for the foreground of each failing pair, in each mode the pair fails
//! in, and the Fix Contrast dialog that lists those proposals in a table with a check box each.
//!
//! A pair's Fix button applies the proposal of its foreground alone. The dialog lists one proposal per foreground role
//! with what it fixes and what it breaks (pairs that pass now and fail after it); Apply writes the checked ones as one
//! undo step.

use super::problems::IssueGroup;
use super::scope::{Modes, RoleWrite, Scope, role_edit};
use super::session::SessionEdit;
use super::subject::{ModeExplained, ThemeSubject};
use super::words::FIX_CONTRAST;
use craft_behavior::{ColumnKey, ColumnWidth};
use craft_theme::edit::{Edit, apply_all};
use craft_theme::{Appearance, ColorToken, Mode, Rgba, ThemeDef, ensure_contrast, explain_sized};
use craft_ui::contract::{Bind, BodyCx, CollectionEvent, ColumnKind, ColumnSpec, ShowCollection as _, ShowContainer as _, ToggleColumn};
use craft_ui::dialog::Dialog;
use craft_ui::list::{ListRow, ToggleCell, ToggleState};
use craft_ui::runtime::derived::derived;
use craft_ui::runtime::memory::Remember as _;
use craft_ui::sections::{DialogRole, FooterButton};
use craft_ui::table::Table;
use egui::{Id, Ui};
use std::collections::HashSet;
use std::sync::Arc;

const USE: ColumnKey = ColumnKey::new("use");
const ROLE: ColumnKey = ColumnKey::new("role");
const OLD: ColumnKey = ColumnKey::new("old");
const NEW: ColumnKey = ColumnKey::new("new");
const FIXES: ColumnKey = ColumnKey::new("fixes");
const BREAKS: ColumnKey = ColumnKey::new("breaks");

/// The proposal for one foreground role: its colour in each mode it fails in, before and after.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Fix {
    pub(crate) fg: ColorToken,
    pub(crate) modes: Vec<(Mode, Rgba, Rgba)>,
    /// The failing pairs with this foreground.
    pub(crate) fixes: usize,
    /// The pairs that pass now and fail after the fix, in any mode.
    pub(crate) breaks: usize,
}

impl Fix {
    fn colors(&self, pick: impl Fn(&(Mode, Rgba, Rgba)) -> Rgba) -> String {
        let glyph = |mode| if mode == Mode::Light { "\u{2600} " } else { "\u{263E} " };
        let both = self.modes.len() > 1;
        self.modes.iter().map(|entry| format!("{}{}", if both { glyph(entry.0) } else { "" }, pick(entry).to_hex())).collect::<Vec<_>>().join("  ")
    }
}

/// One proposal per foreground of `groups`: in each mode the foreground fails in, the nearest colour that meets every
/// minimum it fails there.
pub(crate) fn fixes_for(views: &[Arc<ModeExplained>], groups: &[IssueGroup]) -> Vec<Fix> {
    let mut fixes: Vec<Fix> = Vec::new();
    for group in groups {
        if fixes.iter().any(|fix| fix.fg == group.fg) {
            continue;
        }
        let same: Vec<&IssueGroup> = groups.iter().filter(|other| other.fg == group.fg).collect();
        let modes = views
            .iter()
            .filter_map(|view| {
                let tokens = &view.explained.resolved.tokens;
                let old = tokens.color(group.fg);
                let mut color = old.with_alpha(255);
                let mut failed = false;
                for check in same.iter().flat_map(|group| group.checks.iter()).filter(|(mode, _)| *mode == view.mode).map(|(_, check)| check) {
                    failed = true;
                    color = ensure_contrast(color, tokens.color(check.bg).with_alpha(255), check.minimum);
                }
                failed.then_some((view.mode, old, color))
            })
            .collect();
        fixes.push(Fix { fg: group.fg, modes, fixes: same.len(), breaks: 0 });
    }
    fixes
}

/// The edit that writes `fixes` in `scope`: one undo step.
pub(crate) fn fix_edit(theme: &ThemeDef, scope: &Scope, fixes: &[Fix], label: &str) -> SessionEdit {
    SessionEdit::set(edits_of(theme, scope, fixes), label.to_owned())
}

fn edits_of(theme: &ThemeDef, scope: &Scope, fixes: &[Fix]) -> Vec<Edit> {
    fixes
        .iter()
        .flat_map(|fix| {
            fix.modes
                .iter()
                .flat_map(move |&(mode, _, new)| role_edit(theme, scope, Modes::One(mode), fix.fg, RoleWrite::Color(new)).edits().to_vec())
        })
        .collect()
}

/// The proposals with their breaks counted: each applied to a copy of the theme and explained again in every mode.
/// Derived once per subject.
fn proposals(ctx: &egui::Context, subject: &ThemeSubject<'_>, views: &[Arc<ModeExplained>], groups: &[IssueGroup], scope: &Scope) -> Arc<Vec<Fix>> {
    derived(ctx, Id::NULL.with("craft-theme-editor.fix-contrast"), subject, || {
        let failing: HashSet<(Mode, ColorToken, ColorToken)> =
            groups.iter().flat_map(|group| group.checks.iter().map(|(mode, check)| (*mode, check.fg, check.bg))).collect();
        let mut fixes = fixes_for(views, groups);
        for fix in &mut fixes {
            let Ok(fixed) = apply_all(subject.theme, &edits_of(subject.theme, scope, std::slice::from_ref(fix))) else { continue };
            fix.breaks = views
                .iter()
                .map(|view| {
                    let appearance = Appearance { mode: view.mode, ..subject.appearance };
                    let explained = explain_sized(&fixed, appearance, subject.app, subject.sizes);
                    explained.resolved.warnings.iter().filter(|check| !failing.contains(&(view.mode, check.fg, check.bg))).count()
                })
                .sum();
        }
        fixes
    })
}

/// The roles left unchecked in the open dialog.
#[derive(Clone, Default)]
struct Unchecked(Vec<ColorToken>);

/// What the dialog did in one pass.
pub(crate) struct Answer {
    pub(crate) closed: bool,
    pub(crate) edit: Option<SessionEdit>,
}

/// Shows the Fix Contrast dialog over `groups`; Apply sends the checked proposals as one edit.
pub(crate) fn show(
    ui: &mut Ui,
    cx: &mut BodyCx<'_>,
    subject: &ThemeSubject<'_>,
    views: &[Arc<ModeExplained>],
    groups: &[IssueGroup],
    scope: &Scope,
    editable: bool,
) -> Answer {
    let fixes = proposals(ui.ctx(), subject, views, groups, scope);
    let mut unchecked = cx.memory::<Unchecked>().0.clone();
    let mut open = true;
    let columns = vec![
        ColumnSpec::new(USE, "Use", ColumnWidth::Controls(2.0)).kind(ColumnKind::Toggle(ToggleColumn::sweepable())),
        ColumnSpec::new(ROLE, "Role", ColumnWidth::Content),
        ColumnSpec::new(OLD, "Old", ColumnWidth::Content),
        ColumnSpec::new(NEW, "New", ColumnWidth::Content),
        ColumnSpec::new(FIXES, "Fixes", ColumnWidth::Controls(3.0)).numeric(),
        ColumnSpec::new(BREAKS, "Breaks", ColumnWidth::Controls(3.0)).numeric(),
    ];
    let order: Vec<u64> = (0..fixes.len() as u64).collect();
    let shown = Dialog::new("Fix Contrast")
        .opened(Bind::bound(&mut open))
        .buttons([FooterButton::new("Apply", DialogRole::Accept).enabled(editable), FooterButton::new("Cancel", DialogRole::Cancel)])
        .show(ui, |ui, _| {
            let events = Table::<u64>::new("Proposed changes", columns.clone())
                .empty("No failing pairs")
                .max_rows(10)
                .show_items(ui, &craft_behavior::keyed(&order, |at: &u64| *at), &mut |key, icx| {
                    let fix = &fixes[*key as usize];
                    ListRow::new(fix.fg.path())
                        .cells(icx.cells())
                        .cell(OLD, fix.colors(|entry| entry.1))
                        .cell(NEW, fix.colors(|entry| entry.2))
                        .cell(FIXES, fix.fixes.to_string())
                        .cell(BREAKS, fix.breaks.to_string())
                        .toggle(ToggleCell::check(USE, ToggleState::of(!unchecked.contains(&fix.fg)), "Use {row}"))
                })
                .events;
            for event in events {
                if let CollectionEvent::Toggle(edit) = event
                    && let Some(cell) = edit.value()
                    && let Some(fix) = fixes.get(cell.key as usize)
                {
                    unchecked.retain(|role| *role != fix.fg);
                    if !cell.on {
                        unchecked.push(fix.fg);
                    }
                }
            }
        });
    let mut answer = Answer { closed: !open || shown.closed.is_some(), edit: None };
    if shown.picked == Some(0) {
        let checked: Vec<Fix> = fixes.iter().filter(|fix| !unchecked.contains(&fix.fg)).cloned().collect();
        if !checked.is_empty() {
            answer.edit = Some(fix_edit(subject.theme, scope, &checked, FIX_CONTRAST));
        }
    }
    cx.memory::<Unchecked>().0 = if answer.closed { Vec::new() } else { unchecked };
    answer
}
