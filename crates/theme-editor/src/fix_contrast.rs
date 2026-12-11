//! Fixing contrast: the Fix Contrast dialog, which lists the proposals of [`craft_theme::report::counted_fixes`] (the
//! nearest passing colour for the foreground of each failing pair, in each mode the pair fails in) in a table with a
//! check box each.
//!
//! A pair's Fix button applies the proposal of its foreground alone. The dialog lists one proposal per foreground role
//! with what it fixes and what it breaks (pairs that pass now and fail after it); Apply writes the checked ones as one
//! undo step.

use super::session::SessionEdit;
use super::subject::{ModeExplained, ThemeSubject, explained_modes};
use super::words::FIX_CONTRAST;
use craft_behavior::{ColumnKey, ColumnWidth};
use craft_theme::edit::Scope;
use craft_theme::report::{Fix, IssueGroup, counted_fixes, default_fixes, fix_edits};
use craft_theme::{ColorToken, Mode, Rgba, ThemeDef};
use craft_ui::contract::{Bind, BodyCx, CollectionEvent, ColumnKind, ColumnSpec, ShowCollection as _, ShowContainer as _, ToggleColumn};
use craft_ui::dialog::Dialog;
use craft_ui::list::{ListRow, ToggleCell, ToggleState};
use craft_ui::runtime::derived::derived;
use craft_ui::runtime::memory::Remember as _;
use craft_ui::sections::{DialogRole, FooterButton};
use craft_ui::table::Table;
use egui::{Id, Ui};
use std::sync::Arc;

const USE: ColumnKey = ColumnKey::new("use");
const ROLE: ColumnKey = ColumnKey::new("role");
const OLD: ColumnKey = ColumnKey::new("old");
const NEW: ColumnKey = ColumnKey::new("new");
const FIXES: ColumnKey = ColumnKey::new("fixes");
const BREAKS: ColumnKey = ColumnKey::new("breaks");
const LEFT: ColumnKey = ColumnKey::new("left");

/// A proposal's colours as the table shows them: `#aabbcc`, or `light #aabbcc  dark #ddeeff` when it moves both modes.
fn colors(fix: &Fix, pick: impl Fn(&(Mode, Rgba, Rgba)) -> Rgba) -> String {
    let glyph = |mode| format!("{} ", crate::code::Mark::of_mode(mode).word());
    let both = fix.modes.len() > 1;
    fix.modes
        .iter()
        .map(|entry| format!("{}{}", if both { glyph(entry.0) } else { String::new() }, pick(entry).to_hex()))
        .collect::<Vec<_>>()
        .join("  ")
}

/// The edit that writes `fixes` in `scope`: one undo step.
pub(crate) fn fix_edit(theme: &ThemeDef, scope: &Scope, fixes: &[Fix], label: &str) -> SessionEdit {
    SessionEdit::set(fix_edits(theme, scope, fixes), label.to_owned())
}

/// The proposals with their breaks counted, derived once per subject.
fn proposals(ctx: &egui::Context, subject: &ThemeSubject<'_>, views: &[Arc<ModeExplained>], groups: &[IssueGroup], scope: &Scope) -> Arc<Vec<Fix>> {
    derived(ctx, Id::NULL.with("craft-theme-editor.fix-contrast"), subject, || {
        counted_fixes(subject.theme, scope, subject.appearance, subject.sizes, &explained_modes(views), groups)
    })
}

/// The roles left unchecked in the open dialog; none stored until a row is toggled, when it starts as the fixes that
/// break a passing pair (the ones `theme.fixContrast` skips by default).
#[derive(Clone, Default)]
struct Unchecked(Option<Vec<ColorToken>>);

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
    let mut unchecked = cx.memory::<Unchecked>().0.clone().unwrap_or_else(|| {
        let used = default_fixes(&fixes, false);
        fixes.iter().map(|fix| fix.fg).filter(|fg| used.iter().all(|fix| fix.fg != *fg)).collect()
    });
    let mut open = true;
    let columns = vec![
        ColumnSpec::new(USE, "Use", ColumnWidth::Controls(2.0)).kind(ColumnKind::Toggle(ToggleColumn::sweepable())),
        ColumnSpec::new(ROLE, "Role", ColumnWidth::Content),
        ColumnSpec::new(OLD, "Old", ColumnWidth::Content),
        ColumnSpec::new(NEW, "New", ColumnWidth::Content),
        ColumnSpec::new(FIXES, "Fixes", ColumnWidth::Controls(3.0)).numeric(),
        ColumnSpec::new(BREAKS, "Breaks", ColumnWidth::Controls(3.0)).numeric(),
        ColumnSpec::new(LEFT, "Left", ColumnWidth::Controls(3.0)).numeric(),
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
                        .cell(OLD, colors(fix, |entry| entry.1))
                        .cell(NEW, colors(fix, |entry| entry.2))
                        .cell(FIXES, fix.fixes.to_string())
                        .cell(BREAKS, fix.breaks.to_string())
                        .cell(LEFT, fix.left.to_string())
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
    cx.memory::<Unchecked>().0 = if answer.closed { None } else { Some(unchecked) };
    answer
}
