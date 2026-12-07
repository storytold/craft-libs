//! The view of a colour role: its value and source in each mode, the chain it follows, and the contrast pairs it is in.

use super::{Editing, InspectorOutput, blocked_sources, srgba};
use crate::chip::app_badge;
use crate::code::{SourceInput, SourceKind, app_sets, derived_code, parse, rule_step, source_code, step_code, step_color};
use crate::editing::{HeldColor, color_edits, session_edits};
use crate::scope::{ModeLink, Modes, RoleWrite, Scope, role_edit};
use crate::selection::{Selected, Selection};
use crate::session::Compound;
use crate::subject::ModeExplained;
use craft_behavior::ColumnWidth;
use craft_behavior::{EditEvent, IconId};
use craft_color_ui::ui::ColorPopover;
use craft_theme::edit::{self, Edit, Key, Seed, Value};
use craft_theme::variant::Tone;
use craft_theme::{ColorToken, Mode, Rgba, ThemeDef};
use craft_ui::buttons::{IconButton, Link};
use craft_ui::choice::Swatch;
use craft_ui::contract::{Bind, Entry, Gap, Props as _, Show as _, ShowContainer as _, Sizing, clicked};
use craft_ui::display::Picture;
use craft_ui::display::{Shade, Text};
use craft_ui::layout_components::{Grid, Row, Stack};
use craft_ui::list::{ThumbAspect, ThumbSize};
use craft_ui::pickers::ComboBox;
use craft_ui::primitives::ContentPainterCx;
use craft_ui::runtime::memory::Remember as _;
use craft_ui::sections::Section;
use egui::Ui;
use std::collections::BTreeSet;
use std::sync::Arc;

const ONE: [ColumnWidth; 1] = [ColumnWidth::fill(1.0)];
const TWO: [ColumnWidth; 2] = [ColumnWidth::fill(1.0), ColumnWidth::fill(1.0)];

/// The glyph of a mode's column; high contrast adds `hc`.
fn mode_glyph(mode: Mode) -> &'static str {
    if mode == Mode::Light { "☀" } else { "☾" }
}

fn column_label(editing: Option<&Editing<'_>>, mode: Mode) -> String {
    match editing {
        Some(editing) if editing.scope.slot().high_contrast => format!("{} hc", mode_glyph(mode)),
        _ => mode_glyph(mode).to_owned(),
    }
}

/// The pin `token` holds in `mode` of `theme`'s scope.
fn held(theme: &ThemeDef, scope: &Scope, mode: Mode, token: ColorToken) -> Option<Value> {
    edit::read(theme, &Key::Pin(scope.slot(), mode, token))
}

/// Whether `token`'s value in any mode differs from the saved theme's.
pub(super) fn changed(editing: &Editing<'_>, modes: &[Arc<ModeExplained>], token: ColorToken) -> bool {
    modes.iter().any(|column| held(editing.theme, editing.scope, column.mode, token) != held(editing.saved, editing.scope, column.mode, token))
}

/// What a column's text was last refused for: the typed role would loop.
#[derive(Clone, Default)]
struct Refused(Option<(ColorToken, String)>);

/// The edit that sets `token`'s source to `input` in `modes`: a step is the role's own rule where it is, else the step's
/// colour in each mode's scale.
fn source_edit(editing: &Editing<'_>, modes: Modes, token: ColorToken, input: SourceInput, columns: &[Arc<ModeExplained>]) -> Compound {
    let mut edits: Vec<Edit> = Vec::new();
    for mode in modes.in_theme(editing.theme) {
        let write = match input {
            SourceInput::Hex(color) => RoleWrite::Color(color),
            SourceInput::Role(target) => RoleWrite::Reference(target),
            SourceInput::Step(seed, n) => {
                let Some(column) = columns.iter().find(|column| column.mode == mode) else { continue };
                let Some(origin) = column.explained.color(token) else { continue };
                if rule_step(origin.source) == Some((seed, n)) {
                    RoleWrite::Follow
                } else {
                    RoleWrite::Color(step_color(&column.explained.ramps, seed, n))
                }
            }
        };
        edits.extend(role_edit(editing.theme, editing.scope, Modes::One(mode), token, write).edits().iter().cloned());
    }
    edits.into()
}

/// The write that restores the saved theme's pin.
fn saved_write(saved: Option<Value>) -> RoleWrite {
    match saved {
        Some(Value::Pin(entry)) => match (entry.reference, entry.color) {
            (Some(target), _) => RoleWrite::Reference(target),
            (None, Some(color)) => RoleWrite::Color(color),
            (None, None) => RoleWrite::Follow,
        },
        _ => RoleWrite::Follow,
    }
}

/// The codes a source field offers: every scale step and every role that does not loop.
fn options(token: ColorToken, blocked: &BTreeSet<ColorToken>) -> Vec<Entry<String>> {
    let steps = Seed::ALL.iter().flat_map(|seed| (1..=12).map(move |n| step_code(*seed, n)));
    let roles = ColorToken::ALL.iter().filter(|role| **role != token && !blocked.contains(*role)).map(|role| role.path().to_owned());
    steps.chain(roles).map(|code| Entry::new(code.clone(), code)).collect()
}

/// The colour a code stands for in `column`, for the swatch beside it in the list.
fn code_color(column: &ModeExplained, code: &str) -> Option<Rgba> {
    match parse(code)? {
        SourceInput::Role(role) => Some(column.explained.resolved.tokens.color(role)),
        SourceInput::Step(seed, n) => Some(step_color(&column.explained.ramps, seed, n)),
        SourceInput::Hex(color) => Some(color),
    }
}

pub(super) fn role_view(
    ui: &mut Ui,
    token: ColorToken,
    modes: &[Arc<ModeExplained>],
    editing: Option<&Editing<'_>>,
    selected: &Selected,
    out: &mut InspectorOutput,
) {
    let _ = selected;
    if modes.iter().all(|column| column.explained.color(token).is_none()) {
        return;
    }
    value_section(ui, token, modes, editing, out);
    from_section(ui, token, modes, editing, out);
    // Used by (U8) has its place here: a section over the traced places of the role.
    contrast_section(ui, token, modes, out);
}

fn value_section(ui: &mut Ui, token: ColorToken, modes: &[Arc<ModeExplained>], editing: Option<&Editing<'_>>, out: &mut InspectorOutput) {
    let link = editing.map(|editing| editing.link);
    let mut toggled = false;
    Section::fixed("Value")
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
                    column_view(ui, token, column, modes, editing, out);
                }
            });
        });
    if toggled {
        out.link = Some(if link == Some(ModeLink::Linked) { ModeLink::Unlinked } else { ModeLink::Linked });
    }
}

fn column_view(
    ui: &mut Ui,
    token: ColorToken,
    column: &Arc<ModeExplained>,
    modes: &[Arc<ModeExplained>],
    editing: Option<&Editing<'_>>,
    out: &mut InspectorOutput,
) {
    let Some(origin) = column.explained.color(token) else { return };
    let label = column_label(editing, column.mode);
    let code = source_code(origin);
    let Some(editing) = editing else {
        Stack::new().gap(Gap::Tight).show(ui, |ui, _| {
            Text::new(label.clone()).shade(Shade::Muted).show(ui);
            Swatch::new(format!("Colour {label}"), srgba(origin.value)).id_salt(("value", column.mode == Mode::Dark)).show(ui);
            Text::new(code.code.clone()).show(ui);
        });
        return;
    };
    let editable = editing.read_only.is_none();
    let edit_modes = Modes::of(editing.link, column.mode);
    let key = Key::Pin(editing.scope.slot(), column.mode, token);
    let pin = match edit::read(editing.theme, &key) {
        Some(Value::Pin(entry)) => Some(entry),
        _ => None,
    };
    let saved = held(editing.saved, editing.scope, column.mode, token);
    let differs = held(editing.theme, editing.scope, column.mode, token) != saved;
    let graphs =
        edit_modes.in_theme(editing.theme).into_iter().filter_map(|mode| modes.iter().find(|other| other.mode == mode)).map(|other| &other.graph);
    let blocked = blocked_sources(graphs, token);
    let options = options(token, &blocked);

    let app_scope = editing.app;
    let app_value = app_scope.is_some() && app_sets(editing.theme, editing.scope, token);
    Stack::new().gap(Gap::Tight).show(ui, |ui, cx| {
        Row::new().gap(Gap::Tight).show(ui, |ui, _| {
            if let Some(scope) = app_scope {
                app_badge(ui, scope.app);
            }
            Text::new(label.clone()).shade(Shade::Muted).show(ui);
        });
        let shown = pin.and_then(|entry| entry.color).unwrap_or(origin.value);
        let well = ColorPopover::new(format!("Colour {label}"), Bind::bound(cx.memory::<HeldColor>().of(shown))).wide().show(ui);
        if editable {
            out.edits.extend(color_edits(&well.events, "Set colour", |color: Rgba| {
                role_edit(editing.theme, editing.scope, edit_modes, token, RoleWrite::Color(color))
            }));
        }
        Row::new().gap(Gap::Tight).show(ui, |ui, cx| {
            let combo = ComboBox::new(format!("Source {label}"), Bind::given(code.code.clone()), &options)
                .enabled(editable)
                .sizing(Sizing::FillWidth)
                .edit_target(format!("{}{label}", token.path()))
                .decorate(|text: &String, row| match code_color(column, text) {
                    Some(color) => row.thumb(ThumbSize::Small, crate::chip::chip(color)),
                    None => row,
                })
                .show(ui);
            let accepted = |text: &String| match parse(text) {
                Some(SourceInput::Role(role)) if blocked.contains(&role) => None,
                Some(input) => Some(source_edit(editing, edit_modes, token, input, modes)),
                None => None,
            };
            out.edits.extend(session_edits(&combo.edit.events, "Set source", accepted));
            let refused = cx.memory::<Refused>();
            for event in combo.edit.events.iter() {
                let text = match event {
                    EditEvent::Update { value, .. } => Some(value),
                    EditEvent::Commit { after, .. } | EditEvent::Set { after, .. } => Some(after),
                    _ => None,
                };
                if let Some(text) = text {
                    refused.0 = match parse(text) {
                        Some(SourceInput::Role(role)) if blocked.contains(&role) => Some((token, text.clone())),
                        _ => None,
                    };
                }
            }
            if let Some((at, text)) = &refused.0
                && *at == token
            {
                Text::new(format!("⊘ {text}")).tone(Tone::Bad).tooltip("Would loop").show(ui);
            }

            let follows = if app_scope.is_some() { !app_value } else { code.kind.follows() };
            let (icon, tip) = if follows {
                (IconId::new("link"), format!("Set by hand: {}", origin.value.to_hex()))
            } else {
                (IconId::new("unlink"), format!("Follow {}", derived_code(origin)))
            };
            if clicked(&IconButton::new(icon).label(format!("Source link {label}")).tooltip(tip).enabled(editable).show(ui)) {
                let write = if follows { RoleWrite::Color(origin.value) } else { RoleWrite::Follow };
                out.edits.push(crate::session::SessionEdit::set(role_edit(editing.theme, editing.scope, edit_modes, token, write), "Set source"));
            }
            if differs && clicked(&IconButton::new(IconId::new("undo")).label(format!("Revert {label}")).tooltip("Revert").enabled(editable).show(ui))
            {
                let write = saved_write(saved.clone());
                out.edits
                    .push(crate::session::SessionEdit::set(role_edit(editing.theme, editing.scope, Modes::One(column.mode), token, write), "Revert"));
            }
            if code.moved_for.is_some() {
                Text::new("◐")
                    .shade(Shade::Muted)
                    .tooltip(format!("Moved by the contrast pass to read on {}", code.moved_for.map_or("", ColorToken::path)))
                    .show(ui);
            }
        });
        if let Some(theme_origin) =
            app_scope.and_then(|scope| scope.themed.iter().find(|other| other.mode == column.mode)).and_then(|other| other.explained.color(token))
        {
            Row::new().gap(Gap::Tight).show(ui, |ui, _| {
                Swatch::new(format!("Theme colour {label}"), srgba(theme_origin.value)).id_salt(("theme-value", column.mode == Mode::Dark)).show(ui);
                Text::new(source_code(theme_origin).code).shade(Shade::Muted).tooltip("The theme's value, which every other app shows").show(ui);
                if clicked(&IconButton::new(IconId::new("link")).label(format!("Theme value {label}")).tooltip("Show in all apps").show(ui)) {
                    out.scope_all = true;
                }
            });
        }
    });
}

/// One link of a source chain.
enum Link_ {
    Role(ColorToken),
    Step(Seed, usize),
    Hex(String),
    Anchor(ColorToken),
}

/// The chain `token` follows in `column`: roles up to the seed step or colour at its end.
fn chain(token: ColorToken, column: &ModeExplained) -> Vec<Link_> {
    let mut parts = Vec::new();
    let mut at = token;
    let mut seen = BTreeSet::from([token]);
    while let Some(origin) = column.explained.color(at) {
        let code = source_code(origin);
        match (code.kind, parse(&code.code)) {
            (_, Some(SourceInput::Role(next))) if seen.insert(next) => {
                parts.push(Link_::Role(next));
                at = next;
            }
            (SourceKind::Derived, Some(SourceInput::Step(seed, n))) => {
                parts.push(Link_::Step(seed, n));
                if let Some(anchor) = origin.anchoring {
                    parts.push(Link_::Anchor(anchor.on));
                }
                break;
            }
            _ => {
                parts.push(Link_::Hex(code.code));
                break;
            }
        }
    }
    parts
}

fn from_section(ui: &mut Ui, token: ColorToken, modes: &[Arc<ModeExplained>], editing: Option<&Editing<'_>>, out: &mut InspectorOutput) {
    Section::fixed("From").show(ui, |ui, _| {
        for column in modes {
            Row::new().gap(Gap::Tight).show(ui, |ui, _| {
                Text::new(mode_glyph(column.mode)).shade(Shade::Muted).show(ui);
                // The app's own colour is the first link; the theme's chain follows it.
                let mut parts = chain(token, column);
                if let Some((editing, scope)) = editing.and_then(|editing| editing.app.map(|scope| (editing, scope)))
                    && let Some(Value::Pin(entry)) = held(editing.theme, editing.scope, column.mode, token)
                {
                    app_badge(ui, scope.app);
                    if let (Some(color), None) = (entry.color, entry.reference) {
                        let themed = scope.themed.iter().find(|other| other.mode == column.mode);
                        parts = std::iter::once(Link_::Hex(color.to_hex()))
                            .chain(themed.map(|themed| chain(token, themed)).unwrap_or_default())
                            .collect();
                    }
                }
                for part in parts {
                    Text::new("←").shade(Shade::Muted).show(ui);
                    match part {
                        Link_::Role(role) => {
                            if clicked(&Link::new(role.path()).id_salt((column.mode == Mode::Dark, role.path())).show(ui)) {
                                out.select = Some(Selection::Role(role));
                            }
                        }
                        Link_::Step(seed, n) => {
                            let code = step_code(seed, n);
                            if clicked(&Link::new(code.clone()).id_salt((column.mode == Mode::Dark, code)).show(ui)) {
                                out.select = Some(Selection::Seed(seed));
                            }
                        }
                        Link_::Hex(hex) => {
                            Text::new(hex).show(ui);
                        }
                        Link_::Anchor(role) => {
                            if clicked(
                                &Link::new(format!("⟂ {}", role.path()))
                                    .tooltip("Kept at its distance from it")
                                    .id_salt((column.mode == Mode::Dark, "anchor"))
                                    .show(ui),
                            ) {
                                out.select = Some(Selection::Role(role));
                            }
                        }
                    }
                }
            });
        }
    });
}

fn contrast_section(ui: &mut Ui, token: ColorToken, modes: &[Arc<ModeExplained>], out: &mut InspectorOutput) {
    let Some(first) = modes.first() else { return };
    let pairs: Vec<_> = first.explained.pairs_of(token).map(|report| (report.pair.fg, report.pair.bg)).collect();
    if pairs.is_empty() {
        return;
    }
    Section::fixed("Contrast").show(ui, |ui, _| {
        for &(fg, bg) in &pairs {
            let (other, side) = if fg == token { (bg, "on") } else { (fg, "under") };
            Row::new().gap(Gap::Tight).show(ui, |ui, _| {
                let tokens = &first.explained.resolved.tokens;
                Picture::painter(format!("{} on {}", fg.path(), bg.path()), ThumbAspect::new(3, 2), sample(tokens.color(fg), tokens.color(bg)))
                    .id_salt((side, other.path()))
                    .show(ui);
                if clicked(&Link::new(other.path()).id_salt((side, other.path(), "link")).show(ui)) {
                    out.select = Some(Selection::Role(other));
                }
                for column in modes {
                    if let Some(report) = column.explained.pairs.iter().find(|report| report.pair.fg == fg && report.pair.bg == bg) {
                        let pair = &report.pair;
                        let mark = if pair.passes() { "✓" } else { "✗" };
                        Text::new(format!("{} {:.1} {mark} {:.1}", mode_glyph(column.mode), pair.ratio, pair.minimum)).shade(Shade::Muted).show(ui);
                    }
                }
            });
        }
    });
}

/// The "Aa" sample's glyph height as a share of the sample's height.
const SAMPLE_TEXT_RATIO: f32 = 0.6;

/// "Aa" in `foreground` on `background`: how the pair reads.
fn sample(foreground: Rgba, background: Rgba) -> impl Fn(&ContentPainterCx, egui::Rect) + 'static {
    move |cx, rect| {
        let color = |rgba: Rgba| egui::Color32::from_rgba_unmultiplied(rgba.0[0], rgba.0[1], rgba.0[2], rgba.0[3]);
        cx.painter.rect_filled(rect, 0.0, color(background));
        cx.painter.text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            "Aa",
            egui::FontId::proportional(rect.height() * SAMPLE_TEXT_RATIO),
            color(foreground),
        );
    }
}
