//! The view of a seed: its colour in each mode, the scale it makes, the roles it drives and, after an edit, which of
//! them moved.

use super::{Editing, InspectorOutput, srgba};
use crate::code::{reached_code, step_code, step_color};
use crate::editing::{HeldColor, color_edits};
use crate::scope::{ModeLink, Modes, seed_edit};
use crate::selection::Selection;
use crate::subject::{ModeExplained, ThemeSubject};
use craft_behavior::{ColumnWidth, IconId};
use craft_color_ui::ui::ColorPopover;
use craft_theme::edit::{self, Key, Seed, Value};
use craft_theme::graph::Reached;
use craft_theme::{ColorToken, Explained, Mode, Rgba, Srgba, ThemeDef, explain_sized};
use craft_ui::buttons::{IconButton, Link};
use craft_ui::choice::{Swatch, SwatchTable};
use craft_ui::contract::{Bind, Gap, MemoProps, Props as _, Show as _, ShowContainer as _, clicked};
use craft_ui::display::{Shade, Text};
use craft_ui::layout_components::{Grid, Row, Stack};
use craft_ui::runtime::derived::derived;
use craft_ui::runtime::env::Label;
use craft_ui::runtime::memory::Remember as _;
use craft_ui::sections::Section;
use egui::{Id, Ui};
use std::collections::BTreeMap;
use std::sync::Arc;

const ONE: [ColumnWidth; 1] = [ColumnWidth::fill(1.0)];
const TWO: [ColumnWidth; 2] = [ColumnWidth::fill(1.0), ColumnWidth::fill(1.0)];

/// The scale has one cell per step.
const STEPS: usize = 12;

fn mode_glyph(mode: Mode) -> &'static str {
    if mode == Mode::Light { "☀" } else { "☾" }
}

/// The colour of `seed` in `mode` of `theme`: the mode's own value, else the theme's.
fn seed_value(theme: &ThemeDef, mode: Mode, seed: Seed) -> Rgba {
    let read = |key: Key| match edit::read(theme, &key) {
        Some(Value::Color(color)) => Some(color),
        _ => None,
    };
    read(Key::ModeSeed(mode, seed)).or_else(|| read(Key::Seed(seed))).unwrap_or(Rgba::rgb(0, 0, 0))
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
        Drives { all, steps, via, families }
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
    scale_section(ui, seed, modes, &drives, out);
    drives_section(ui, &drives, out);
    if let Some(editing) = editing {
        edit_section(ui, seed, modes, &drives, editing, out);
    }
}

fn colour_section(ui: &mut Ui, seed: Seed, modes: &[Arc<ModeExplained>], editing: Option<&Editing<'_>>, out: &mut InspectorOutput) {
    let link = editing.map(|editing| editing.link);
    let mut toggled = false;
    Section::fixed("Colour")
        .controls(|ui, _| {
            if let Some(link) = link {
                let (icon, tip) = match link {
                    ModeLink::Linked => ("link", "☀☾ linked: edits write both modes"),
                    ModeLink::Unlinked => ("unlink", "☀☾ unlinked: edits write one mode"),
                };
                toggled = clicked(&IconButton::new(IconId::new(icon)).label("Link modes").tooltip(tip).show(ui));
            }
        })
        .show(ui, |ui, _| {
            let columns: &'static [ColumnWidth] = if modes.len() > 1 { &TWO } else { &ONE };
            Grid::new(columns).gap(Gap::Tight).show(ui, |ui, _| {
                for column in modes {
                    let value =
                        editing.map_or_else(|| step_color(&column.explained.ramps, seed, 1), |editing| seed_value(editing.theme, column.mode, seed));
                    let label = mode_glyph(column.mode);
                    Stack::new().gap(Gap::Tight).show(ui, |ui, cx| {
                        Text::new(label).shade(Shade::Muted).show(ui);
                        match editing {
                            Some(editing) if editing.read_only.is_none() => {
                                let edit_modes = Modes::of(editing.link, column.mode);
                                let well =
                                    ColorPopover::new(format!("Seed {label}"), Bind::bound(cx.memory::<HeldColor>().of(value))).wide().show(ui);
                                out.edits
                                    .extend(color_edits(&well.events, "Set seed", |color: Rgba| seed_edit(editing.theme, edit_modes, seed, color)));
                            }
                            _ => {
                                Swatch::new(format!("Seed {label}"), srgba(value)).id_salt(("seed", column.mode == Mode::Dark)).show(ui);
                            }
                        }
                        Text::new(value.to_hex()).show(ui);
                    });
                }
            });
        });
    if toggled {
        out.link = Some(if link == Some(ModeLink::Linked) { ModeLink::Unlinked } else { ModeLink::Linked });
    }
}

fn scale_section(ui: &mut Ui, seed: Seed, modes: &[Arc<ModeExplained>], drives: &Drives, out: &mut InspectorOutput) {
    Section::fixed("Scale").show(ui, |ui, _| {
        for column in modes {
            let cells: Vec<(Label, Srgba)> = (1..=STEPS)
                .map(|n| {
                    let roles: Vec<&str> = drives.steps.get(&n).map(|roles| roles.iter().map(|role| role.path()).collect()).unwrap_or_default();
                    let name = if roles.is_empty() { step_code(seed, n) } else { format!("{}: {}", step_code(seed, n), roles.join(", ")) };
                    (Label::from(name), srgba(step_color(&column.explained.ramps, seed, n)))
                })
                .collect();
            Row::new().gap(Gap::Tight).show(ui, |ui, _| {
                Text::new(mode_glyph(column.mode)).shade(Shade::Muted).show(ui);
                let table = SwatchTable::new(format!("Scale {}", mode_glyph(column.mode)), &cells).per_row(STEPS).span(true).tips(true).show_all(ui);
                let first = table.selected.and_then(|index| drives.steps.get(&(index + 1))).and_then(|roles| roles.first());
                if let Some(&role) = first {
                    out.select = Some(Selection::Role(role));
                }
            });
        }
    });
}

fn drives_section(ui: &mut Ui, drives: &Drives, out: &mut InspectorOutput) {
    Section::fixed(format!("Drives {} roles", drives.all.len())).show(ui, |ui, _| {
        let families: Vec<String> = drives.families.iter().map(|(name, count)| format!("{name} {count}")).collect();
        Text::new(families.join(" · ")).shade(Shade::Muted).show(ui);
        for (n, roles) in &drives.steps {
            Row::new().gap(Gap::Tight).show(ui, |ui, _| {
                Text::new(format!("▸ step {n}")).shade(Shade::Muted).show(ui);
                role_links(ui, ("step", *n), roles, out);
            });
        }
        for (through, roles) in &drives.via {
            Row::new().gap(Gap::Tight).show(ui, |ui, _| {
                Text::new("▸ via").shade(Shade::Muted).show(ui);
                role_links(ui, ("via", through.path()), std::slice::from_ref(through), out);
                Text::new("→").shade(Shade::Muted).show(ui);
                role_links(ui, ("via-roles", through.path()), roles, out);
            });
        }
    });
}

/// A link per role, each selecting its role.
fn role_links(ui: &mut Ui, group: impl std::hash::Hash + std::fmt::Debug + Copy, roles: &[ColorToken], out: &mut InspectorOutput) {
    for role in roles {
        if clicked(&Link::new(role.path()).id_salt((group, role.path())).show(ui)) {
            out.select = Some(Selection::Role(*role));
        }
    }
}

/// The failing pairs of `explained`.
fn failing(explained: &Explained) -> usize {
    explained.pairs.iter().filter(|report| !report.pair.passes()).count()
}

/// The roles `seed` drives that have another colour than before the latest step, and the failing pairs before and
/// after. Empty when that step left the seed's colour alone.
fn moved(
    seed: Seed,
    modes: &[Arc<ModeExplained>],
    drives: &Drives,
    editing: &Editing<'_>,
) -> Option<(Mode, Vec<(ColorToken, Rgba, Rgba)>, (usize, usize))> {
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

fn edit_section(ui: &mut Ui, seed: Seed, modes: &[Arc<ModeExplained>], drives: &Drives, editing: &Editing<'_>, out: &mut InspectorOutput) {
    let Some((mode, rows, (was, is))) = moved(seed, modes, drives, editing) else { return };
    Section::fixed("Edit").show(ui, |ui, _| {
        for &(token, old, new) in &rows {
            Row::new().gap(Gap::Tight).show(ui, |ui, _| {
                if clicked(&Link::new(token.path()).id_salt(("edit", token.path())).show(ui)) {
                    out.select = Some(Selection::Role(token));
                }
                Swatch::new(format!("{} before", token.path()), srgba(old)).id_salt(("before", token.path())).show(ui);
                Text::new("→").shade(Shade::Muted).show(ui);
                Swatch::new(format!("{} after", token.path()), srgba(new)).id_salt(("after", token.path())).show(ui);
            });
        }
        if was != is {
            Text::new(format!("⚠ {was} → {is} {}", mode_glyph(mode))).tooltip("Contrast issues before and after").show(ui);
        }
    });
}
