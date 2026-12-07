//! The view of a colour role: its value and source in each mode, the chain it follows, and the contrast pairs it is in.

use super::{Editing, InspectorOutput, blocked_sources, srgba};
use crate::chip::Badge;
use crate::code::{Mark, SourceInput, SourceKind, app_sets, derived_code, parse, rule_step, source_code, step_code, step_color};
use crate::editing::{HeldColor, color_edits, session_edits};
use crate::scope::{ModeLink, Modes, RoleWrite, Scope, role_edit};
use crate::selection::{ContrastPair, Selected, Selection};
use crate::session::{Compound, SessionEdit};
use crate::subject::ModeExplained;
use craft_behavior::ColumnWidth;
use craft_behavior::{EditEvent, EditEvents, IconId};
use craft_color_ui::ui::{ColorPopover, PickedColor};
use craft_theme::edit::{self, Edit, Key, Seed, Value};
use craft_theme::variant::Tone;
use craft_theme::{ColorToken, Explained, Mode, Rgba, ThemeDef};
use craft_ui::buttons::{Button, IconButton, Link};
use craft_ui::choice::Swatch;
use craft_ui::contract::{Bind, Entry, Gap, MemoProps, MemoView, Outbox, Props as _, Show as _, ShowContainer as _, Sizing, clicked};
use craft_ui::display::Picture;
use craft_ui::display::{Icon, Shade, Text};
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

/// The name of a mode's column: `light` or `dark`; high contrast adds `hc`.
fn column_label(editing: Option<&Editing<'_>>, mode: Mode) -> String {
    match editing {
        Some(editing) if editing.scope.slot().high_contrast => format!("{} hc", Mark::of_mode(mode).word()),
        _ => Mark::of_mode(mode).word().to_owned(),
    }
}

/// The marks of a column named `label` by [`column_label`].
fn show_column_marks(ui: &mut Ui, mode: Mode, label: &str) {
    Mark::of_mode(mode).show(ui);
    if label.ends_with("hc") {
        Mark::HighContrast.show(ui);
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

/// The colour a code stands for in `explained`, for the swatch beside it in the list.
fn code_color(explained: &Explained, code: &str) -> Option<Rgba> {
    match parse(code)? {
        SourceInput::Role(role) => Some(explained.resolved.tokens.color(role)),
        SourceInput::Step(seed, n) => Some(step_color(&explained.ramps, seed, n)),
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
    let issue = match selected.get() {
        Selection::Issue(pair) => Some(*pair),
        _ => None,
    };
    if modes.iter().all(|column| column.explained.color(token).is_none()) {
        return;
    }
    value_section(ui, token, modes, editing, out);
    from_section(ui, token, modes, editing, out);
    super::used_by::used_by(ui, editing, out);
    contrast_section(ui, token, modes, editing, issue, out);
}

fn value_section(ui: &mut Ui, token: ColorToken, modes: &[Arc<ModeExplained>], editing: Option<&Editing<'_>>, out: &mut InspectorOutput) {
    let link = editing.map(|editing| editing.link);
    let mut toggled = false;
    Section::fixed("Value")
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
                    mode_column(ui, token, column, modes, editing, out);
                }
            });
        });
    if toggled {
        out.link = Some(if link == Some(ModeLink::Linked) { ModeLink::Unlinked } else { ModeLink::Linked });
    }
}

/// The column of one mode, shown from the values it shows; what the user did in it comes back as [`ColumnInput`] and
/// becomes edits here, where the theme is.
fn mode_column(
    ui: &mut Ui,
    token: ColorToken,
    column: &Arc<ModeExplained>,
    modes: &[Arc<ModeExplained>],
    editing: Option<&Editing<'_>>,
    out: &mut InspectorOutput,
) {
    let Some(origin) = column.explained.color(token) else { return };
    let mode = column.mode;
    let label = column_label(editing, mode);
    let code = source_code(origin);
    let mut input = Vec::new();
    let Some(editing) = editing else {
        let view = ColumnView { token, mode, label, value: origin.value, code: code.code, edit: None, input: Outbox::new(&mut input) };
        MemoView::new(("craft-theme-editor.inspector.column", mode), view, column_view).show(ui);
        return;
    };
    let edit_modes = Modes::of(editing.link, mode);
    let pin = match edit::read(editing.theme, &Key::Pin(editing.scope.slot(), mode, token)) {
        Some(Value::Pin(entry)) => Some(entry),
        _ => None,
    };
    let saved = held(editing.saved, editing.scope, mode, token);
    let differs = held(editing.theme, editing.scope, mode, token) != saved;
    let graphs =
        edit_modes.in_theme(editing.theme).into_iter().filter_map(|mode| modes.iter().find(|other| other.mode == mode)).map(|other| &other.graph);
    let blocked = blocked_sources(graphs, token);
    let app_scope = editing.app;
    let follows = if app_scope.is_some() { !app_sets(editing.theme, editing.scope, token) } else { code.kind.follows() };
    let link_tip = if follows { format!("Set by hand: {}", origin.value.to_hex()) } else { format!("Follow {}", derived_code(origin)) };
    let theme_value = app_scope
        .and_then(|scope| scope.themed.iter().find(|other| other.mode == mode))
        .and_then(|other| other.explained.color(token))
        .map(|theme_origin| ThemeValue { color: theme_origin.value, code: source_code(theme_origin).code });
    let edit = ColumnEdit {
        editable: editing.read_only.is_none(),
        shown: pin.and_then(|entry| entry.color).unwrap_or(origin.value),
        blocked: blocked.clone(),
        explained_at: Arc::as_ptr(&column.explained).addr(),
        explained: Arc::clone(&column.explained),
        follows,
        link_tip,
        differs,
        moved_for: code.moved_for,
        badge: app_scope.map(|scope| Badge::of(scope.app)),
        theme_value,
    };
    let view = ColumnView { token, mode, label, value: origin.value, code: code.code, edit: Some(edit), input: Outbox::new(&mut input) };
    MemoView::new(("craft-theme-editor.inspector.column", mode), view, column_view).show(ui);
    let set = |modes: Modes, write: RoleWrite| role_edit(editing.theme, editing.scope, modes, token, write);
    for input in input {
        match input {
            ColumnInput::Picked(events) => {
                out.edits.extend(color_edits(&events, "Set colour", |color: Rgba| set(edit_modes, RoleWrite::Color(color))))
            }
            ColumnInput::Source(events) => {
                let accepted = |text: &String| match parse(text) {
                    Some(SourceInput::Role(role)) if blocked.contains(&role) => None,
                    Some(input) => Some(source_edit(editing, edit_modes, token, input, modes)),
                    None => None,
                };
                out.edits.extend(session_edits(&events, "Set source", accepted));
            }
            ColumnInput::Link => {
                let write = if follows { RoleWrite::Color(origin.value) } else { RoleWrite::Follow };
                out.edits.push(SessionEdit::set(set(edit_modes, write), "Set source"));
            }
            ColumnInput::Revert => out.edits.push(SessionEdit::set(set(Modes::One(mode), saved_write(saved.clone())), "Revert")),
            ColumnInput::ThemeValue => out.scope_all = true,
        }
    }
}

/// What a mode's column shows, and where its input goes.
#[derive(MemoProps)]
struct ColumnView<'a> {
    token: ColorToken,
    mode: Mode,
    label: String,
    /// The role's colour in the mode.
    value: Rgba,
    /// Its source as a code.
    code: String,
    /// The controls; without them the column shows its value read-only.
    edit: Option<ColumnEdit>,
    input: Outbox<'a, ColumnInput>,
}

/// What an editable column shows besides its value.
#[derive(MemoProps)]
struct ColumnEdit {
    editable: bool,
    /// The well's colour: the pin's own colour, else the value.
    shown: Rgba,
    /// The roles the source field refuses: each would close a loop.
    blocked: BTreeSet<ColorToken>,
    /// Where the mode's explanation is: a new draft is explained into a new `Arc`, so its address stands for its
    /// content.
    explained_at: usize,
    /// The mode's explanation, from which the source list colours each offered code.
    #[memo_props(covered_by = "explained_at", reason = "an explanation is never changed in place; a new one is a new Arc")]
    explained: Arc<Explained>,
    /// Whether the role follows its source; the link button breaks or restores that.
    follows: bool,
    link_tip: String,
    /// Whether the mode's pin differs from the saved theme's: the column offers a revert.
    differs: bool,
    /// The foreground the contrast pass moved the role for.
    moved_for: Option<ColorToken>,
    /// In an app scope, the app's badge.
    badge: Option<Badge>,
    /// In an app scope, the theme's own value, which every other app shows.
    theme_value: Option<ThemeValue>,
}

/// The theme's value of a role under an app's.
#[derive(MemoProps)]
struct ThemeValue {
    color: Rgba,
    code: String,
}

/// What the user did in a column.
enum ColumnInput {
    /// The well's colour moved.
    Picked(EditEvents<PickedColor>),
    /// The source field's edit.
    Source(EditEvents<String>),
    /// The link button was clicked.
    Link,
    /// The revert button was clicked.
    Revert,
    /// The theme value's link was clicked.
    ThemeValue,
}

fn column_view(props: &mut ColumnView<'_>, ui: &mut Ui) {
    let ColumnView { token, mode, label, value, code, edit, input } = props;
    let (token, dark) = (*token, *mode == Mode::Dark);
    let Some(edit) = edit else {
        Stack::new().gap(Gap::Tight).show(ui, |ui, _| {
            show_column_marks(ui, *mode, label);
            Swatch::new(format!("Colour {label}"), srgba(*value)).id_salt(("value", dark)).show(ui);
            Text::new(code.clone()).show(ui);
        });
        return;
    };
    let ColumnEdit { editable, shown, blocked, explained, follows, link_tip, differs, moved_for, badge, theme_value, .. } = edit;
    let editable = *editable;
    let options = options(token, blocked);
    Stack::new().gap(Gap::Tight).show(ui, |ui, cx| {
        Row::new().gap(Gap::Tight).show(ui, |ui, _| {
            if let Some(badge) = badge {
                badge.show(ui);
            }
            show_column_marks(ui, *mode, label);
        });
        let well = ColorPopover::new(format!("Colour {label}"), Bind::bound(cx.memory::<HeldColor>().of(*shown))).wide().show(ui);
        if editable && !well.events.is_empty() {
            input.send(ColumnInput::Picked(well.events));
        }
        Row::new().gap(Gap::Tight).show(ui, |ui, cx| {
            let combo = ComboBox::new(format!("Source {label}"), Bind::given(code.clone()), &options)
                .enabled(editable)
                .sizing(Sizing::FillWidth)
                .edit_target(format!("{} {label}", token.path()))
                .decorate(|text: &String, row| match code_color(explained, text) {
                    Some(color) => row.thumb(ThumbSize::Small, crate::chip::chip(color)),
                    None => row,
                })
                .show(ui);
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
                Icon::new(IconId::new("ban").into()).tone(Tone::Bad).show(ui);
                Text::new(text.to_string()).tone(Tone::Bad).tooltip("Would loop").show(ui);
            }
            if !combo.edit.events.is_empty() {
                input.send(ColumnInput::Source(combo.edit.events));
            }
            let icon = IconId::new(if *follows { "link" } else { "unlink" });
            if clicked(&IconButton::new(icon).label(format!("Source link {label}")).tooltip(link_tip.clone()).enabled(editable).show(ui)) {
                input.send(ColumnInput::Link);
            }
            if *differs
                && clicked(&IconButton::new(IconId::new("undo")).label(format!("Revert {label}")).tooltip("Revert").enabled(editable).show(ui))
            {
                input.send(ColumnInput::Revert);
            }
            if let Some(on) = moved_for {
                Icon::new(Mark::Moved.icon().into()).tooltip(format!("Moved by the contrast pass to read on {}", on.path())).show(ui);
            }
        });
        if let Some(theme_value) = theme_value {
            Row::new().gap(Gap::Tight).show(ui, |ui, _| {
                Swatch::new(format!("Theme colour {label}"), srgba(theme_value.color)).id_salt(("theme-value", dark)).show(ui);
                Text::new(theme_value.code.clone()).shade(Shade::Muted).tooltip("The theme's value, which every other app shows").show(ui);
                if clicked(&IconButton::new(IconId::new("link")).label(format!("Theme value {label}")).tooltip("Show in all apps").show(ui)) {
                    input.send(ColumnInput::ThemeValue);
                }
            });
        }
    });
}

/// One link of a source chain.
#[derive(MemoProps)]
enum Part {
    Role(ColorToken),
    Step(#[memo_props(hash = "a plain enum")] Seed, usize),
    Hex(String),
    Anchor(ColorToken),
}

/// The chain `token` follows in `column`: roles up to the seed step or colour at its end.
fn chain(token: ColorToken, column: &ModeExplained) -> Vec<Part> {
    let mut parts = Vec::new();
    let mut at = token;
    let mut seen = BTreeSet::from([token]);
    while let Some(origin) = column.explained.color(at) {
        let code = source_code(origin);
        match (code.kind, parse(&code.code)) {
            (_, Some(SourceInput::Role(next))) if seen.insert(next) => {
                parts.push(Part::Role(next));
                at = next;
            }
            (SourceKind::Derived, Some(SourceInput::Step(seed, n))) => {
                parts.push(Part::Step(seed, n));
                if let Some(anchor) = origin.anchoring {
                    parts.push(Part::Anchor(anchor.on));
                }
                break;
            }
            _ => {
                parts.push(Part::Hex(code.code));
                break;
            }
        }
    }
    parts
}

/// The chain of each mode: in an app scope that pins the role, the app's own colour is the first link and the
/// theme's chain follows it.
fn from_section(ui: &mut Ui, token: ColorToken, modes: &[Arc<ModeExplained>], editing: Option<&Editing<'_>>, out: &mut InspectorOutput) {
    let rows = modes
        .iter()
        .map(|column| {
            let mut row = FromRow { mode: column.mode, badge: None, parts: chain(token, column) };
            if let Some((editing, scope)) = editing.and_then(|editing| editing.app.map(|scope| (editing, scope)))
                && let Some(Value::Pin(entry)) = held(editing.theme, editing.scope, column.mode, token)
            {
                row.badge = Some(Badge::of(scope.app));
                if let (Some(color), None) = (entry.color, entry.reference) {
                    let themed = scope.themed.iter().find(|other| other.mode == column.mode);
                    row.parts =
                        std::iter::once(Part::Hex(color.to_hex())).chain(themed.map(|themed| chain(token, themed)).unwrap_or_default()).collect();
                }
            }
            row
        })
        .collect();
    let mut select = Vec::new();
    MemoView::new("craft-theme-editor.inspector.from", FromView { rows, select: Outbox::new(&mut select) }, from_view).show(ui);
    if let Some(selection) = select.pop() {
        out.select = Some(selection);
    }
}

/// The source chains of the modes, and where a followed link goes.
#[derive(MemoProps)]
struct FromView<'a> {
    rows: Vec<FromRow>,
    select: Outbox<'a, Selection>,
}

/// One mode's chain, after the app's badge when the app pins the role.
#[derive(MemoProps)]
struct FromRow {
    mode: Mode,
    badge: Option<Badge>,
    parts: Vec<Part>,
}

fn from_view(props: &mut FromView<'_>, ui: &mut Ui) {
    let FromView { rows, select } = props;
    Section::fixed("From").show(ui, |ui, _| {
        for row in rows.iter() {
            let dark = row.mode == Mode::Dark;
            Row::new().gap(Gap::Tight).show(ui, |ui, _| {
                Mark::of_mode(row.mode).show(ui);
                if let Some(badge) = &row.badge {
                    badge.show(ui);
                }
                for part in &row.parts {
                    Text::new("←").shade(Shade::Muted).show(ui);
                    match part {
                        Part::Role(role) => {
                            if clicked(&Link::new(role.path()).id_salt((dark, role.path())).show(ui)) {
                                select.send(Selection::Role(*role));
                            }
                        }
                        Part::Step(seed, n) => {
                            let code = step_code(*seed, *n);
                            if clicked(&Link::new(code.clone()).id_salt((dark, code)).show(ui)) {
                                select.send(Selection::Seed(*seed));
                            }
                        }
                        Part::Hex(hex) => {
                            Text::new(hex.clone()).show(ui);
                        }
                        Part::Anchor(role) => {
                            if clicked(
                                &Link::new(format!("⟂ {}", role.path())).tooltip("Kept at its distance from it").id_salt((dark, "anchor")).show(ui),
                            ) {
                                select.send(Selection::Role(*role));
                            }
                        }
                    }
                }
            });
        }
    });
}

/// The contrast pairs `token` is in, from the first mode, each with its ratio in every mode.
fn contrast_section(
    ui: &mut Ui,
    token: ColorToken,
    modes: &[Arc<ModeExplained>],
    editing: Option<&Editing<'_>>,
    issue: Option<ContrastPair>,
    out: &mut InspectorOutput,
) {
    let Some(first) = modes.first() else { return };
    let tokens = &first.explained.resolved.tokens;
    let pairs: Vec<_> = first
        .explained
        .pairs_of(token)
        .map(|report| {
            let (fg, bg) = (report.pair.fg, report.pair.bg);
            let ratios = modes
                .iter()
                .filter_map(|column| {
                    let report = column.explained.pairs.iter().find(|report| report.pair.fg == fg && report.pair.bg == bg)?;
                    let pair = &report.pair;
                    let tokens = &column.explained.resolved.tokens;
                    Some(Ratio {
                        mode: column.mode,
                        ratio: pair.ratio,
                        minimum: pair.minimum,
                        passes: pair.passes(),
                        colors: [tokens.color(fg), tokens.color(bg)],
                    })
                })
                .collect();
            let expanded = issue.is_some_and(|issue| issue.fg == fg && issue.bg == bg);
            PairRow { fg, bg, colors: [tokens.color(fg), tokens.color(bg)], ratios, expanded }
        })
        .collect();
    if pairs.is_empty() {
        return;
    }
    let mut select = Vec::new();
    let mut fixes = Vec::new();
    let editable = editing.is_some_and(|editing| editing.read_only.is_none());
    let view = ContrastView { token, pairs, editable, select: Outbox::new(&mut select), fixes: Outbox::new(&mut fixes) };
    MemoView::new("craft-theme-editor.inspector.contrast", view, contrast_view).show(ui);
    if let Some(selection) = select.pop() {
        out.select = Some(selection);
    }
    // A fix moves the foreground in one mode only, as one undo step.
    if let Some(editing) = editing {
        for (mode, color) in fixes {
            let edit = role_edit(editing.theme, editing.scope, Modes::One(mode), token, RoleWrite::Color(color));
            out.edits.push(SessionEdit::set(edit, format!("Fix {} {}", token.path(), Mark::of_mode(mode).word())));
        }
    }
}

/// The contrast pairs of a role, and where a followed link goes.
#[derive(MemoProps)]
struct ContrastView<'a> {
    token: ColorToken,
    pairs: Vec<PairRow>,
    #[memo_props(hash = "a plain flag")]
    editable: bool,
    select: Outbox<'a, Selection>,
    /// The mode and the colour a Fix button moves the role to.
    fixes: Outbox<'a, (Mode, Rgba)>,
}

/// One pair: its roles, their colours in the first mode, and its ratio in each mode.
#[derive(MemoProps)]
struct PairRow {
    fg: ColorToken,
    bg: ColorToken,
    /// The foreground's and the background's colour.
    colors: [Rgba; 2],
    ratios: Vec<Ratio>,
    /// The pair an Issue selection names: its row shows the colours and minimums.
    #[memo_props(hash = "a plain flag")]
    expanded: bool,
}

/// A pair's contrast in one mode.
#[derive(MemoProps)]
struct Ratio {
    mode: Mode,
    ratio: f64,
    minimum: f64,
    passes: bool,
    /// The foreground's and the background's colour in this mode.
    colors: [Rgba; 2],
}

fn contrast_view(props: &mut ContrastView<'_>, ui: &mut Ui) {
    let ContrastView { token, pairs, editable, select, fixes } = props;
    Section::fixed("Contrast").show(ui, |ui, _| {
        for PairRow { fg, bg, colors: [fg_color, bg_color], ratios, expanded } in pairs.iter() {
            let (other, side) = if *fg == *token { (*bg, "on") } else { (*fg, "under") };
            Row::new().gap(Gap::Tight).show(ui, |ui, _| {
                Picture::painter(format!("{} on {}", fg.path(), bg.path()), ThumbAspect::new(3, 2), sample(*fg_color, *bg_color))
                    .id_salt((side, other.path()))
                    .show(ui);
                if clicked(&Link::new(other.path()).id_salt((side, other.path(), "link")).show(ui)) {
                    select.send(Selection::Role(other));
                }
                for Ratio { mode, ratio, minimum, passes, colors: [fg_in, bg_in] } in ratios {
                    Row::new().gap(Gap::Tight).show(ui, |ui, _| {
                        Mark::of_mode(*mode).show(ui);
                        Text::new(format!("{ratio:.1}")).shade(Shade::Muted).show(ui);
                        (if *passes { Mark::Passes } else { Mark::Fails }).show(ui);
                        Text::new(format!("{minimum:.1}")).shade(Shade::Muted).show(ui);
                    });
                    // Only the foreground moves (P1/P3), so a Fix is offered on the foreground's own view.
                    if !*passes && *fg == *token {
                        let label = format!("Fix {}", Mark::of_mode(*mode).word());
                        let fix = Button::new(label).id_salt((side, other.path(), "fix", *mode == Mode::Dark)).enabled(*editable).show(ui);
                        if clicked(&fix) {
                            fixes.send((*mode, craft_theme::ensure_contrast(*fg_in, bg_in.with_alpha(255), *minimum)));
                        }
                    }
                }
            });
            if *expanded {
                for Ratio { mode, minimum, colors: [fg_in, bg_in], .. } in ratios {
                    Row::new().gap(Gap::Tight).show(ui, |ui, _| {
                        Mark::of_mode(*mode).show(ui);
                        Text::new(format!("{} on {}, minimum {minimum:.1}", fg_in.to_hex(), bg_in.to_hex())).shade(Shade::Muted).show(ui);
                    });
                }
            }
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
