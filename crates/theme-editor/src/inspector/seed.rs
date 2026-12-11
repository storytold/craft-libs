//! The view of a seed: its colour in each mode, the scale it makes, the roles it drives and, after an edit, which of
//! them moved.

use super::{Editing, InspectorOutput, srgba};
use crate::code::Mark;
use crate::editing::{HeldColor, color_edits};
use crate::selection::Selection;
use crate::subject::{ModeExplained, ThemeSubject};
use craft_behavior::{ColumnWidth, EditEvents, IconId};
use craft_color_ui::ui::{ColorPopover, PickedColor};
use craft_theme::code::{step_code, step_color};
use craft_theme::edit::{self, Key, Seed, Value};
use craft_theme::edit::{ModeLink, Modes, seed_edit};
use craft_theme::graph::Reached;
use craft_theme::{ColorToken, Explained, Mode, Rgba, Srgba, ThemeDef, explain_sized};
use craft_ui::buttons::{IconButton, Link};
use craft_ui::choice::{Swatch, SwatchTable};
use craft_ui::contract::{Bind, Gap, MemoProps, MemoView, Outbox, Props as _, Show as _, ShowContainer as _, clicked};
use craft_ui::display::{Icon, Shade, Text};
use craft_ui::layout_components::{Grid, Row, Stack};
use craft_ui::runtime::derived::derived;
use craft_ui::runtime::env::Label;
use craft_ui::runtime::memory::Remember as _;
use craft_ui::sections::Section;
use craft_ui::style::TypeRole;
use egui::{Id, Ui};
use std::collections::BTreeMap;
use std::sync::Arc;

const ONE: [ColumnWidth; 1] = [ColumnWidth::fill(1.0)];
const TWO: [ColumnWidth; 2] = [ColumnWidth::fill(1.0), ColumnWidth::fill(1.0)];

/// The scale has one cell per step.
const STEPS: usize = 12;

/// The name of a mode's column.
fn mode_glyph(mode: Mode) -> &'static str {
    Mark::of_mode(mode).word()
}

/// The colour of `seed` in `mode` of `theme`: the mode's own value, else the theme's.
fn seed_value(theme: &ThemeDef, mode: Mode, seed: Seed) -> Rgba {
    let read = |key: Key| match edit::read(theme, &key) {
        Some(Value::Color(color)) => Some(color),
        _ => None,
    };
    read(Key::ModeSeed(mode, seed)).or_else(|| read(Key::Seed(seed))).unwrap_or(Rgba::rgb(0, 0, 0))
}

/// Whether `seed`'s colour in any mode differs from the saved theme's.
pub(super) fn changed(editing: &Editing<'_>, modes: &[Arc<ModeExplained>], seed: Seed) -> bool {
    modes.iter().any(|column| seed_value(editing.theme, column.mode, seed) != seed_value(editing.saved, column.mode, seed))
}

/// What the explanation of the draft before the latest step is keyed on: the subject, whose draft revision stands for
/// the history's step.
#[derive(Clone, Copy, MemoProps)]
struct BeforeKey<'a> {
    subject: ThemeSubject<'a>,
    #[memo_props(covered_by = "subject", reason = "the undo history moves with every write of the draft")]
    undo: &'a Arc<ThemeDef>,
}

/// `undo` explained in the mode the panels show, built once per draft revision.
pub(crate) fn before_explained(ctx: &egui::Context, subject: &ThemeSubject<'_>, undo: &Arc<ThemeDef>) -> (Mode, Arc<Explained>) {
    let mode = subject.theme().variants.mode_for(subject.appearance.mode);
    let key = BeforeKey { subject: *subject, undo };
    let explained = derived(ctx, Id::NULL.with("craft-theme-editor.explained-before"), &key, || {
        explain_sized(undo, subject.appearance, subject.app, subject.sizes)
    });
    (mode, explained)
}

/// The roles `seed` drives in the first mode, by the step they take and by the role they follow.
struct Drives {
    all: Vec<(ColorToken, Reached)>,
    steps: BTreeMap<usize, Vec<ColorToken>>,
    via: BTreeMap<ColorToken, Vec<ColorToken>>,
    families: Vec<(&'static str, usize)>,
    /// The roles set by hand that this seed would drive were they not.
    by_hand: Vec<ColorToken>,
}

impl Drives {
    fn of(seed: Seed, modes: &[Arc<ModeExplained>]) -> Drives {
        let all: Vec<_> =
            modes.first().map(|column| column.graph.driven_by(seed)).unwrap_or_default().into_iter().map(|d| (d.token, d.reached)).collect();
        let mut steps: BTreeMap<usize, Vec<ColorToken>> = BTreeMap::new();
        let mut via: BTreeMap<ColorToken, Vec<ColorToken>> = BTreeMap::new();
        let mut counts: BTreeMap<&'static str, usize> = BTreeMap::new();
        for &(token, reached) in &all {
            match reached {
                Reached::Step(n) => steps.entry(n).or_default().push(token),
                Reached::Through(role) => via.entry(role).or_default().push(token),
            }
            *counts.entry(family(token)).or_default() += 1;
        }
        let mut families: Vec<_> = counts.into_iter().collect();
        families.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
        let by_hand = modes.first().map(|column| column.graph.hand_set_under(seed)).unwrap_or_default();
        Drives { all, steps, via, families, by_hand }
    }
}

/// The family of a role: the first part of its code (`state` of `state.selected`).
fn family(token: ColorToken) -> &'static str {
    token.path().split('.').next().unwrap_or_default()
}

pub(super) fn seed_view(ui: &mut Ui, seed: Seed, modes: &[Arc<ModeExplained>], editing: Option<&Editing<'_>>, out: &mut InspectorOutput) {
    if modes.is_empty() {
        return;
    }
    let drives = Drives::of(seed, modes);
    colour_section(ui, seed, modes, editing, out);
    let mut select = Vec::new();
    let mut drive_all = Vec::new();
    let scale = ScaleView {
        seed,
        steps: drives.steps.clone(),
        columns: modes.iter().map(|column| (column.mode, std::array::from_fn(|at| step_color(&column.explained.ramps, seed, at + 1)))).collect(),
        select: Outbox::new(&mut select),
    };
    MemoView::new("craft-theme-editor.inspector.scale", scale, scale_view).show(ui);
    let view = DrivesView {
        count: drives.all.len(),
        families: drives.families.clone(),
        steps: drives.steps.clone(),
        via: drives.via.clone(),
        by_hand: drives.by_hand.clone(),
        seed,
        editable: editing.is_some_and(|editing| editing.read_only.is_none() && editing.app.is_none()),
        drive_all: Outbox::new(&mut drive_all),
        select: Outbox::new(&mut select),
    };
    MemoView::new("craft-theme-editor.inspector.drives", view, drives_view).show(ui);
    if let Some(editing) = editing
        && let Some((mode, rows, (was, is))) = moved(seed, modes, &drives, editing)
    {
        MemoView::new("craft-theme-editor.inspector.edit", EditView { mode, rows, was, is, select: Outbox::new(&mut select) }, edit_view).show(ui);
    }
    super::used_by::used_by(ui, editing, out);
    if let (Some(editing), Some(())) = (editing, drive_all.pop())
        && let Some(first) = modes.first()
    {
        let edit = crate::editing::drive_all(editing.theme, &editing.scope.slot(), Modes::of(editing.link, first.mode), seed, &drives.by_hand);
        out.edits.extend(edit);
    }
    if let Some(selection) = select.pop() {
        out.select = Some(selection);
    }
}

fn colour_section(ui: &mut Ui, seed: Seed, modes: &[Arc<ModeExplained>], editing: Option<&Editing<'_>>, out: &mut InspectorOutput) {
    let link = editing.map(|editing| editing.link);
    let mut toggled = false;
    Section::fixed("Colour")
        .controls(|ui, _| {
            if let Some(link) = link {
                let (icon, tip) = match link {
                    ModeLink::Linked => ("link", "Linked: edits write both modes"),
                    ModeLink::Unlinked => ("unlink", "Unlinked: edits write one mode"),
                };
                toggled = clicked(&IconButton::new(IconId::new(icon)).label("Link modes").tooltip(tip).show(ui));
            }
        })
        .show(ui, |ui, _| {
            let columns: &'static [ColumnWidth] = if modes.len() > 1 { &TWO } else { &ONE };
            Grid::new(columns).gap(Gap::Tight).show(ui, |ui, _| {
                for column in modes {
                    let mode = column.mode;
                    let value = editing.map_or_else(|| step_color(&column.explained.ramps, seed, 1), |editing| seed_value(editing.theme, mode, seed));
                    let mut picked = Vec::new();
                    let view = SeedColumn {
                        mode,
                        value,
                        well: editing.is_some_and(|editing| editing.read_only.is_none() && editing.app.is_none()),
                        locked: editing.is_some_and(|editing| editing.app.is_some()),
                        picked: Outbox::new(&mut picked),
                    };
                    MemoView::new(("craft-theme-editor.inspector.seed-column", mode), view, seed_column).show(ui);
                    if let Some(editing) = editing {
                        let edit_modes = Modes::of(editing.link, mode);
                        for events in picked {
                            out.edits.extend(color_edits(&events, "Set seed", |color: Rgba| seed_edit(editing.theme, edit_modes, seed, color)));
                        }
                    }
                }
            });
        });
    if toggled {
        out.link = Some(if link == Some(ModeLink::Linked) { ModeLink::Unlinked } else { ModeLink::Linked });
    }
}

/// What a mode's column of the seed's colour shows, and where the well's input goes.
#[derive(MemoProps)]
struct SeedColumn<'a> {
    mode: Mode,
    value: Rgba,
    /// Whether the colour shows as a well that edits it, else as a swatch.
    well: bool,
    /// Whether the colour shows read-only because an app is in scope, which a lock says.
    locked: bool,
    picked: Outbox<'a, EditEvents<PickedColor>>,
}

fn seed_column(props: &mut SeedColumn<'_>, ui: &mut Ui) {
    let SeedColumn { mode, value, well, locked, picked } = props;
    let label = mode_glyph(*mode);
    Stack::new().gap(Gap::Tight).show(ui, |ui, cx| {
        Mark::of_mode(*mode).show(ui);
        if *well {
            let shown = ColorPopover::new(format!("Seed {label}"), Bind::bound(cx.memory::<HeldColor>().of(*value))).wide().show(ui);
            if !shown.events.is_empty() {
                picked.send(shown.events);
            }
        } else {
            Swatch::new(format!("Seed {label}"), srgba(*value)).id_salt(("seed", *mode == Mode::Dark)).show(ui);
        }
        Text::new(value.to_hex()).show(ui);
        if *locked {
            Icon::new(IconId::new("lock").into()).tooltip(crate::words::SEEDS_LOCKED).show(ui);
        }
    });
}

/// The seed's scale in each mode, each step named with the roles that take it.
#[derive(MemoProps)]
struct ScaleView<'a> {
    #[memo_props(hash = "a plain enum")]
    seed: Seed,
    /// The roles that take each step.
    steps: BTreeMap<usize, Vec<ColorToken>>,
    /// Each mode with its 12 steps.
    columns: Vec<(Mode, [Rgba; STEPS])>,
    select: Outbox<'a, Selection>,
}

fn scale_view(props: &mut ScaleView<'_>, ui: &mut Ui) {
    let ScaleView { seed, steps, columns, select } = props;
    Section::fixed("Scale").show(ui, |ui, _| {
        for (mode, colors) in columns.iter() {
            let cells: Vec<(Label, Srgba)> = (1..=STEPS)
                .map(|n| {
                    let roles: Vec<&str> = steps.get(&n).map(|roles| roles.iter().map(|role| role.path()).collect()).unwrap_or_default();
                    let name = if roles.is_empty() { step_code(*seed, n) } else { format!("{}: {}", step_code(*seed, n), roles.join(", ")) };
                    (Label::from(name), srgba(colors[n - 1]))
                })
                .collect();
            Row::new().gap(Gap::Tight).show(ui, |ui, _| {
                Mark::of_mode(*mode).show(ui);
                let table = SwatchTable::new(format!("Scale {}", mode_glyph(*mode)), &cells).per_row(STEPS).span(true).tips(true).show_all(ui);
                if let Some(&role) = table.selected.and_then(|index| steps.get(&(index + 1))).and_then(|roles| roles.first()) {
                    select.send(Selection::Role(role));
                }
            });
        }
    });
}

/// The roles the seed drives: the count, the families, and the roles by the step they take and by the role they follow.
#[derive(MemoProps)]
struct DrivesView<'a> {
    count: usize,
    families: Vec<(&'static str, usize)>,
    steps: BTreeMap<usize, Vec<ColorToken>>,
    via: BTreeMap<ColorToken, Vec<ColorToken>>,
    /// The roles set by hand that the seed would drive.
    by_hand: Vec<ColorToken>,
    #[memo_props(hash = "a plain enum")]
    seed: Seed,
    /// Whether Let drive all takes effect: the theme is editable and no app is in scope.
    editable: bool,
    /// Let drive all was clicked.
    drive_all: Outbox<'a, ()>,
    select: Outbox<'a, Selection>,
}

fn drives_view(props: &mut DrivesView<'_>, ui: &mut Ui) {
    let DrivesView { count, families, steps, via, by_hand, seed, editable, drive_all, select } = props;
    Section::fixed(format!("Drives {count}")).show(ui, |ui, _| {
        let families: Vec<String> = families.iter().map(|(name, count)| format!("{name} {count}")).collect();
        Text::new(families.join(" · ")).shade(Shade::Muted).show(ui);
        for (n, roles) in steps.iter() {
            Row::new().gap(Gap::Tight).show(ui, |ui, _| {
                Icon::new(IconId::new("chevron_right").into()).show(ui);
                Text::new(format!("step {n}")).shade(Shade::Muted).show(ui);
                role_links(ui, ("step", *n), roles, select);
            });
        }
        for (through, roles) in via.iter() {
            Row::new().gap(Gap::Tight).show(ui, |ui, _| {
                Icon::new(IconId::new("chevron_right").into()).show(ui);
                Text::new("via").shade(Shade::Muted).show(ui);
                role_links(ui, ("via", through.path()), std::slice::from_ref(through), select);
                Text::new("→").shade(Shade::Muted).show(ui);
                role_links(ui, ("via-roles", through.path()), roles, select);
            });
        }
        if !by_hand.is_empty() {
            Row::new().gap(Gap::Tight).show(ui, |ui, _| {
                Icon::new(IconId::new("unlink").into()).tooltip(crate::words::OVERRIDES).show(ui);
                Text::new(crate::words::overrides_line(by_hand.len())).shade(Shade::Muted).show(ui);
                if clicked(&IconButton::new(IconId::new("undo")).label(crate::words::clear_overrides(*seed)).enabled(*editable).show(ui)) {
                    drive_all.send(());
                }
            });
            Row::new().gap(Gap::Tight).show(ui, |ui, _| role_links(ui, "overrides", by_hand, select));
            if *count == 0 {
                Text::new(crate::words::ALL_OVERRIDDEN).role(TypeRole::Caption).shade(Shade::Muted).show(ui);
            }
        }
    });
}

/// A link per role, each selecting its role.
fn role_links(ui: &mut Ui, group: impl std::hash::Hash + std::fmt::Debug + Copy, roles: &[ColorToken], select: &mut Outbox<'_, Selection>) {
    for role in roles {
        if clicked(&Link::new(role.path()).id_salt((group, role.path())).show(ui)) {
            select.send(Selection::Role(*role));
        }
    }
}

/// The failing pairs of `explained`.
fn failing(explained: &Explained) -> usize {
    explained.pairs.iter().filter(|report| !report.pair.passes()).count()
}

/// The mode of the latest step, the roles it moved with their colour before and after, and the failing pairs before
/// and after.
type Moved = (Mode, Vec<(ColorToken, Rgba, Rgba)>, (usize, usize));

/// The roles `seed` drives that have another colour than before the latest step, and the failing pairs before and
/// after. Empty when that step left the seed's colour alone.
fn moved(seed: Seed, modes: &[Arc<ModeExplained>], drives: &Drives, editing: &Editing<'_>) -> Option<Moved> {
    let before = editing.before?;
    let now = modes.iter().find(|column| column.mode == before.mode)?;
    let changed = modes.iter().any(|column| seed_value(editing.theme, column.mode, seed) != seed_value(before.theme, column.mode, seed));
    if !changed {
        return None;
    }
    let rows = drives
        .all
        .iter()
        .filter_map(|&(token, _)| {
            let (old, new) = (before.explained.color(token)?.value, now.explained.color(token)?.value);
            (old != new).then_some((token, old, new))
        })
        .collect();
    Some((before.mode, rows, (failing(before.explained), failing(&now.explained))))
}

/// The roles the latest step moved, each with its colour before and after, and the failing pairs before and after.
#[derive(MemoProps)]
struct EditView<'a> {
    mode: Mode,
    rows: Vec<(ColorToken, Rgba, Rgba)>,
    was: usize,
    is: usize,
    select: Outbox<'a, Selection>,
}

fn edit_view(props: &mut EditView<'_>, ui: &mut Ui) {
    let EditView { mode, rows, was, is, select } = props;
    Section::fixed("Edit").show(ui, |ui, _| {
        for &(token, old, new) in rows.iter() {
            Row::new().gap(Gap::Tight).show(ui, |ui, _| {
                if clicked(&Link::new(token.path()).id_salt(("edit", token.path())).show(ui)) {
                    select.send(Selection::Role(token));
                }
                Swatch::new(format!("{} before", token.path()), srgba(old)).id_salt(("before", token.path())).show(ui);
                Text::new("→").shade(Shade::Muted).show(ui);
                Swatch::new(format!("{} after", token.path()), srgba(new)).id_salt(("after", token.path())).show(ui);
            });
        }
        if was != is {
            Row::new().gap(Gap::Tight).show(ui, |ui, _| {
                Mark::Issue.show(ui);
                Text::new(format!("{was} → {is}")).tooltip("Contrast issues before and after").show(ui);
                Mark::of_mode(*mode).show(ui);
            });
        }
    });
}
