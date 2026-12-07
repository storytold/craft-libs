//! The Basics panel: the theme's six seeds with their scales, its shape, the read-only sizes and its icon sets, each
//! edited as the session's edits. Name, variants and contrast intent belong to Theme Info.

use crate::editing::{HeldColor, LayerHeader, ReadOnly, Refusal, color_edits, refusal_message, session_edits};
use crate::role_menu::show_menu;
use crate::scope::{ModeLink, Modes, Scope, drive_all, seed_edit};
use crate::selection::{Selection, ShapeKey};
use crate::session::SessionEdit;
use crate::shape_glyph::ShapeGlyph;
use craft_behavior::{EditEvents, IconId};
use craft_color_ui::ui::{ColorPopover, PickedColor};
use craft_theme::edit::{Edit, Key, Meta, PinSlot, Seed, ShapeField, ShapeValue, Value, read};
use craft_theme::graph::DependencyGraph;
use craft_theme::variant::Tone;
use craft_theme::{
    AppIconSetId, AppId, ControlDerivation, Edge, EdgeSeed, Explained, IconPackId, KnobShape, Mode, RESERVED_PREFIX, Radius, RadiusOffset, RadiusSet,
    Rgba, ShapeSeed, Size, Srgba, StatusKind, ThemeDef, WellShape,
};
use craft_theme_store::{AppIconsEntry, PackEntry};
use craft_ui::buttons::{Button, IconButton, ToggleButton};
use craft_ui::choice::{Segmented, SwatchTable};
use craft_ui::contract::{Bind, Entry, Gap, MemoProps, MemoView, Outbox, Pattern, Props, Scroll, Show as _, ShowContainer as _};
use craft_ui::display::{Icon, Shade, Text};
use craft_ui::form::{Field, FieldGroup, Help};
use craft_ui::layout_components::{Row, Stack};
use craft_ui::menu::MenuRow;
use craft_ui::pickers::Select;
use craft_ui::primitives::{IconSet, IconSpec};
use craft_ui::runtime::env::Label;
use craft_ui::runtime::memory::Remember as _;
use craft_ui::sections::Section;
use craft_ui::style::TypeRole;
use craft_ui::text::NumberField;
use egui::Ui;
use std::hash::Hash;

/// What an app's control derivation does, as the help of its field.
const CONTROLS_HELP: &str =
    "same: filled controls share the theme's hover fill. distinct: controls rest on the panel and enforce their contrast pairs, including pins.";

/// The width a bevel starts at when the Size preset has no bevel to start from.
const BEVEL_WIDTH: f32 = 1.0;

/// The most failing pairs a seed's badge lists in its tooltip.
const BADGE_PAIRS: usize = 6;

/// What the Basics panel did in one pass: the session edits it made and the seed or shape field the user picked.
#[derive(Debug, Default)]
#[non_exhaustive]
pub struct BasicsOutput {
    /// The edits made in this pass.
    pub edits: Vec<SessionEdit>,
    /// What a click selected, for the host to write to the one selection.
    pub select: Option<Selection>,
}

/// The theme's basics as a form: each seed with its scale and contrast badge; the shape; the read-only sizes; the icon
/// sets. Every edit comes out as session edits; the fields show the theme given,
/// so a host that gives the running gesture's value shows the gesture.
#[derive(Pattern, Props)]
pub struct Basics<'a> {
    theme: &'a ThemeDef,
    explained: &'a Explained,
    scope: &'a Scope,
    mode: Mode,
    size: Size,
    /// Why the session takes no edits: the fields show disabled, under the reason.
    #[prop]
    read_only: Option<ReadOnly>,
    /// The last refused edit: its first error shows at the field of its value.
    #[prop]
    refused: Option<&'a Refusal>,
    /// The library's icon packs, which the Icons select offers after the built-in sets.
    #[prop]
    packs: &'a [PackEntry],
    /// The library's app-icon sets, which the App icons select offers.
    #[prop]
    app_icon_sets: &'a [AppIconsEntry],
    /// The saved theme: a seed or shape field that differs from it shows the changed mark and a revert.
    #[prop]
    saved: Option<&'a ThemeDef>,
    /// Whether an edit writes every mode of the theme or the shown one.
    #[prop]
    link: ModeLink,
    /// The editor's selection: the selected seed is marked.
    #[prop]
    selected: Option<&'a Selection>,
}

impl<'a> Basics<'a> {
    /// The basics of `theme`, with the pins `explained` (its committed draft explained) applies, edited in `scope` and shown in `mode`,
    /// with the Size preset `size` as the shape a theme value replaces.
    pub fn new(theme: &'a ThemeDef, explained: &'a Explained, scope: &'a Scope, mode: Mode, size: Size) -> Self {
        Basics {
            theme,
            explained,
            scope,
            mode,
            size,
            read_only: None,
            refused: None,
            packs: &[],
            app_icon_sets: &[],
            saved: None,
            link: ModeLink::default(),
            selected: None,
        }
    }

    /// Shows the form across the room offered, scrolling. Returns the edits made and what was selected in this pass.
    pub fn show(self, ui: &mut Ui) -> BasicsOutput {
        let Basics { theme, explained, scope, mode, size, read_only, refused, packs, app_icon_sets, saved, link, selected } = self;
        let form = Form {
            theme,
            explained,
            mode,
            size,
            refused,
            saved,
            link,
            slot: scope.slot(),
            selected,
            editable: read_only.is_none(),
            app_scope: scope.app.is_some(),
            place: "basics",
        };
        let mut out = BasicsOutput::default();
        Stack::new().fill().scroll(Scroll::vertical()).gap(Gap::Section).show(ui, |ui, _| {
            let header = HeaderView { scope: scope.clone(), modes: Modes::of(link, theme.variants.mode_for(mode)), read_only };
            MemoView::new("craft-theme-editor.basics.header", header, header_view).show(ui);
            form.seeds_section(ui, &mut out);
            form.shape_section(ui, &mut out, scope.app.as_ref(), "Shape");
            if let Some(app) = &scope.app {
                form.app_section(ui, &mut out, app);
            }
            form.sizes_section(ui);
            Stack::new().fill_width().gap(Gap::Section).enabled(read_only.is_none()).show(ui, |ui, _| {
                form.icons_section(ui, packs, app_icon_sets, &mut out.edits);
            });
        });
        out
    }
}

/// What every field of the form reads.
pub(crate) struct Form<'a> {
    pub(crate) theme: &'a ThemeDef,
    pub(crate) explained: &'a Explained,
    pub(crate) mode: Mode,
    pub(crate) size: Size,
    pub(crate) refused: Option<&'a Refusal>,
    pub(crate) saved: Option<&'a ThemeDef>,
    pub(crate) link: ModeLink,
    /// The pin map the seed actions write.
    pub(crate) slot: PinSlot,
    pub(crate) selected: Option<&'a Selection>,
    /// Whether the session takes edits; controls outside a disabled stack follow it.
    pub(crate) editable: bool,
    /// Whether an app is in scope: the seeds belong to the theme, so they take no edit there.
    pub(crate) app_scope: bool,
    /// Where the form shows, which keeps the ids of its rows apart when two places show the same field.
    pub(crate) place: &'static str,
}

/// One tier of the radius offset and the preset radius it moves.
struct Tier {
    key: ShapeKey,
    label: &'static str,
    get: fn(&RadiusOffset) -> Option<f32>,
    put: fn(&mut RadiusOffset, Option<f32>),
    preset: fn(&RadiusSet) -> f32,
}

/// The offset tiers, in the order of the Shape rows.
const TIERS: [Tier; 4] = [
    Tier { key: ShapeKey::Controls, label: "Controls", get: |o| o.control, put: |o, v| o.control = v, preset: |r| r.control },
    Tier { key: ShapeKey::Popups, label: "Popups", get: |o| o.surface, put: |o, v| o.surface = v, preset: |r| r.surface },
    Tier { key: ShapeKey::Windows, label: "Windows", get: |o| o.window, put: |o, v| o.window = v, preset: |r| r.window },
    Tier { key: ShapeKey::Panels, label: "Panels", get: |o| o.panel, put: |o, v| o.panel = v, preset: |r| r.panel },
];

/// The shape a theme (`app` is `None`) or one app's section sets itself, before any merge.
fn own_shape(theme: &ThemeDef, app: Option<&AppId>) -> ShapeSeed {
    match app {
        None => theme.shape,
        Some(id) => theme.apps.get(id).and_then(|a| a.shape),
    }
    .unwrap_or(NO_SHAPE)
}

/// A shape that sets nothing.
const NO_SHAPE: ShapeSeed = ShapeSeed { radius: None, radius_offset: None, button_radius: None, edge: None, knob: None, wells: None };

/// The colour of `seed` in `mode`: the mode's own value, else the shared one.
fn seed_color(theme: &ThemeDef, mode: Mode, seed: Seed) -> Rgba {
    let color = |key: Key| match read(theme, &key) {
        Some(Value::Color(color)) => Some(color),
        _ => None,
    };
    color(Key::ModeSeed(mode, seed)).or_else(|| color(Key::Seed(seed))).unwrap_or(Rgba::rgb(0, 0, 0))
}

/// A radius as a row shows it: `full` for pills, else points.
fn points(value: f32) -> String {
    if value >= Radius::Full.px() { "full".to_owned() } else { format!("{value}") }
}

/// What a row of the Shape section needs besides its control: its key, help line, and the value that reverts it to
/// the saved theme when it differs.
struct ShapeRow {
    key: ShapeKey,
    label: &'static str,
    field: ShapeField,
    help: Option<String>,
    revert: Option<ShapeValue>,
}

impl Form<'_> {
    /// The section of `app`, shown only in its scope: how its controls derive from the theme's, as a view of that
    /// value. Its shape is the Shape section's rows, which write the app's values over the theme's.
    fn app_section(&self, ui: &mut Ui, out: &mut BasicsOutput, app: &AppId) {
        let controls = self.theme.apps.get(app).map_or(ControlDerivation::default(), |section| section.controls);
        let wanted = Key::AppControls(app.clone());
        let help = refusal_message(self.refused, |key| *key == wanted)
            .map_or(RowHelp::Text(CONTROLS_HELP.into()), |message| RowHelp::Refused(message.into()));
        Section::fixed(app.as_str().to_owned()).show(ui, |ui, _| {
            let mut picked = Vec::new();
            let view = ControlsView { controls, help: help.clone(), editable: self.editable, picked: Outbox::new(&mut picked) };
            MemoView::new(("craft-theme-editor.basics.controls", app.as_str()), view, controls_view).show(ui);
            for events in picked {
                out.edits.extend(session_edits(&events, "Controls", |c| Some(Edit::SetAppControls { app: app.clone(), controls: *c })));
            }
        });
    }

    /// The failing contrast pairs whose foreground or background `seed` drives, as `fg / bg`.
    fn failing_pairs(&self, graph: &DependencyGraph, seed: Seed) -> Vec<String> {
        let driven: Vec<_> = graph.driven_by(seed).into_iter().map(|d| d.token).collect();
        self.explained
            .resolved
            .warnings
            .iter()
            .filter(|check| driven.contains(&check.fg) || driven.contains(&check.bg))
            .map(|check| format!("{} / {}", check.fg.path(), check.bg.path()))
            .collect()
    }

    /// Whether the seed differs from the saved theme in the shown mode.
    fn seed_changed(&self, seed: Seed) -> bool {
        let mode = self.theme.variants.mode_for(self.mode);
        self.saved.is_some_and(|saved| seed_color(saved, mode, seed) != seed_color(self.theme, mode, seed))
    }

    /// The seeds: one row each with its well, a button that selects it, the changed mark, the scale of 12 steps and the
    /// contrast badge. Each row is a view of the values it shows, so input in one row runs that row alone and an edit
    /// runs the rows whose values it changed.
    fn seeds_section(&self, ui: &mut Ui, out: &mut BasicsOutput) {
        let (theme, mode) = (self.theme, self.theme.variants.mode_for(self.mode));
        let modes = Modes::of(self.link, mode);
        let graph = DependencyGraph::from_explained(self.explained);
        Section::fixed("Seeds").show(ui, |ui, _| {
            Stack::new().fill_width().gap(Gap::Tight).show(ui, |ui, _| {
                for seed in Seed::ALL {
                    let mut input = Vec::new();
                    let row = SeedRow {
                        seed,
                        color: seed_color(theme, mode, seed),
                        steps: self.scale(seed),
                        failing: self.failing_pairs(&graph, seed),
                        drives: graph.driven_by(seed).len(),
                        by_hand: graph.hand_set_under(seed).into_iter().map(|token| token.path().to_owned()).collect(),
                        on: matches!(self.selected, Some(Selection::Seed(s)) if *s == seed),
                        changed: self.seed_changed(seed),
                        editable: self.editable && !self.app_scope,
                        locked: self.app_scope,
                        input: Outbox::new(&mut input),
                    };
                    MemoView::new(("craft-theme-editor.basics.seed", crate::code::seed_code(seed)), row, seed_row).show(ui);
                    for input in input {
                        match input {
                            SeedInput::Picked(events) => {
                                out.select = Some(Selection::Seed(seed));
                                let label = format!("{} seed", crate::code::seed_code(seed));
                                out.edits.extend(color_edits(&events, &label, |color| seed_edit(theme, modes, seed, color)));
                            }
                            SeedInput::Selected => out.select = Some(Selection::Seed(seed)),
                            SeedInput::DriveAll => {
                                let roles = graph.hand_set_under(seed);
                                out.edits.extend(drive_all(theme, &self.slot, modes, seed, &roles));
                            }
                        }
                    }
                }
            });
        });
    }

    /// The 12 steps of `seed`'s scale in the shown mode.
    fn scale(&self, seed: Seed) -> [Rgba; 12] {
        let ramps = &self.explained.ramps;
        let ramp = match seed {
            Seed::Neutral => &ramps.neutral,
            Seed::Accent => &ramps.accent,
            Seed::Good => ramps.status.get(StatusKind::Good),
            Seed::Warn => ramps.status.get(StatusKind::Warn),
            Seed::Bad => ramps.status.get(StatusKind::Bad),
            Seed::Info => ramps.status.get(StatusKind::Info),
        };
        std::array::from_fn(|at| ramp.step(at + 1))
    }

    /// The Shape section of the theme (`app` is `None`) or of the app's own shape, titled `title`: one row per field of
    /// plan section 7. A row not set shows the value in force; a row that differs from the saved theme shows the
    /// changed mark and a revert.
    pub(crate) fn shape_section(&self, ui: &mut Ui, out: &mut BasicsOutput, app: Option<&AppId>, title: &str) {
        let fixed = self.theme.shape_for(app).unwrap_or(NO_SHAPE).radius;
        let mut convert = false;
        Section::fixed(title.to_owned())
            .controls(|ui, _| {
                convert = fixed.is_some() && Button::new("Use Offsets").enabled(self.editable).show(ui).clicks > 0;
            })
            .show(ui, |ui, _| {
                FieldGroup::new(title.to_owned()).show(ui, |ui, _| self.shape_rows(ui, out, app, None));
            });
        if let (true, Some(set)) = (convert, fixed) {
            out.edits.push(SessionEdit::set(self.use_offsets(app, set), "Use Offsets"));
        }
    }

    /// The row of the one shape field `key`, as the Shape section shows it: the Inspector's shape view shows it over the
    /// field's other values.
    pub(crate) fn shape_field(&self, ui: &mut Ui, out: &mut BasicsOutput, app: Option<&AppId>, key: ShapeKey) {
        FieldGroup::new("Shape field").show(ui, |ui, _| self.shape_rows(ui, out, app, Some(key)));
    }

    /// The rows of the shape fields in the order of plan section 7: every one, or only `only`.
    fn shape_rows(&self, ui: &mut Ui, out: &mut BasicsOutput, app: Option<&AppId>, only: Option<ShapeKey>) {
        let own = own_shape(self.theme, app);
        let saved_own = self.saved.map(|saved| own_shape(saved, app));
        let force = self.theme.shape_for(app).unwrap_or(NO_SHAPE);
        let fixed = force.radius;
        let offsets = force.radius_offset.unwrap_or_default();
        let shown = |key: ShapeKey| only.is_none_or(|only| only == key);
        for tier in TIERS.iter().filter(|tier| shown(tier.key)) {
            self.offset_row(ui, out, app, tier, own, saved_own, fixed, offsets);
        }
        if shown(ShapeKey::Buttons) {
            self.buttons_row(ui, out, app, own, saved_own, fixed);
        }
        if shown(ShapeKey::Edge) {
            self.edge_row(ui, out, app, own, saved_own, force);
        }
        if shown(ShapeKey::Knob) {
            self.knob_row(ui, out, app, own, saved_own, force);
        }
        if shown(ShapeKey::Wells) {
            self.wells_row(ui, out, app, own, saved_own, force);
        }
    }

    /// The edits that convert a fixed radius set into offsets against the Comfortable preset.
    fn use_offsets(&self, app: Option<&AppId>, set: RadiusSet) -> Vec<Edit> {
        let preset = craft_theme::sizes::builtin(Size::Comfortable).base.radius;
        let mut offset = RadiusOffset::default();
        for tier in &TIERS {
            let delta = (tier.preset)(&set) - (tier.preset)(&preset);
            (tier.put)(&mut offset, (delta != 0.0).then_some(delta));
        }
        let mut edits = vec![shape_edit(app, ShapeValue::Radius(None)), shape_edit(app, ShapeValue::RadiusOffset(Some(offset)))];
        if set.button != preset.button {
            edits.push(shape_edit(app, ShapeValue::ButtonRadius(Some(set.button))));
        }
        edits
    }

    /// One row: `row`'s label and `control`, then the changed mark and the revert when the row differs from the saved
    /// theme, shown as a view of those values. `edits` turns the control's input into session edits; an edit or a
    /// revert selects the row's key.
    fn shape_row(
        &self,
        ui: &mut Ui,
        out: &mut BasicsOutput,
        app: Option<&AppId>,
        row: ShapeRow,
        control: ShapeControl,
        mut edits: impl FnMut(ShapeInput) -> Vec<SessionEdit>,
    ) {
        let ShapeRow { key, label, field, help, revert } = row;
        let wanted = shape_key(app, field);
        let help = refusal_message(self.refused, |k| *k == wanted)
            .map(|message| RowHelp::Refused(message.into()))
            .or(help.map(|text| RowHelp::Text(text.into())));
        let mut input = Vec::new();
        let view = ShapeRowView { label, help, changed: revert.is_some(), editable: self.editable, control, input: Outbox::new(&mut input) };
        MemoView::new(("craft-theme-editor.basics.shape", self.place, app.map(AppId::as_str), label), view, shape_row_view).show(ui);
        let mut picked = false;
        for input in input {
            if matches!(input, ShapeInput::Revert) {
                if let Some(value) = &revert {
                    out.edits.push(SessionEdit::set(shape_edit(app, value.clone()), format!("Revert {label}")));
                    picked = true;
                }
                continue;
            }
            let made = edits(input);
            picked |= !made.is_empty();
            out.edits.extend(made);
        }
        if picked {
            out.select = Some(Selection::Shape(key));
        }
    }

    /// The row of one radius offset tier. A fixed radius set shows its value read-only.
    #[allow(clippy::too_many_arguments)]
    fn offset_row(
        &self,
        ui: &mut Ui,
        out: &mut BasicsOutput,
        app: Option<&AppId>,
        tier: &Tier,
        own: ShapeSeed,
        saved_own: Option<ShapeSeed>,
        fixed: Option<RadiusSet>,
        in_force: RadiusOffset,
    ) {
        let own_offset = own.radius_offset.unwrap_or_default();
        let set = (tier.get)(&own_offset);
        let shown = set.or((tier.get)(&in_force)).unwrap_or(0.0);
        let row = ShapeRow { key: tier.key, label: tier.label, field: ShapeField::RadiusOffset, help: None, revert: None };
        if let Some(radius) = fixed {
            let control = ShapeControl::Offset { shown, derived: false, fixed: Some((tier.preset)(&radius)) };
            self.shape_row(ui, out, app, row, control, |_| Vec::new());
            return;
        }
        let help = {
            let at = |size: Size| points(((tier.preset)(&craft_theme::sizes::builtin(size).base.radius) + shown).max(0.0));
            format!("= {} · {}", at(Size::Comfortable), at(Size::Compact))
        };
        let revert = saved_own.and_then(|saved| {
            let before = saved.radius_offset.unwrap_or_default();
            (tier.get)(&before).ne(&set).then(|| {
                let mut offset = own_offset;
                (tier.put)(&mut offset, (tier.get)(&before));
                ShapeValue::RadiusOffset((offset != RadiusOffset::default()).then_some(offset))
            })
        });
        let control = ShapeControl::Offset { shown, derived: set.is_none(), fixed: None };
        self.shape_row(ui, out, app, ShapeRow { help: Some(help), revert, ..row }, control, |input| match input {
            ShapeInput::Number(typed) => session_edits(&typed, tier.label, |v: &Option<f64>| {
                let mut offset = own_offset;
                (tier.put)(&mut offset, Some((*v)? as f32));
                Some(shape_edit(app, ShapeValue::RadiusOffset(Some(offset))))
            }),
            _ => Vec::new(),
        });
    }

    /// The Buttons row: a number of points or Full, stored as `button_radius`.
    fn buttons_row(
        &self,
        ui: &mut Ui,
        out: &mut BasicsOutput,
        app: Option<&AppId>,
        own: ShapeSeed,
        saved_own: Option<ShapeSeed>,
        fixed: Option<RadiusSet>,
    ) {
        let preset = craft_theme::sizes::builtin(self.size).base.radius;
        let radius = fixed.unwrap_or(preset);
        let force = self.theme.shape_for(app).and_then(|s| s.button_radius).unwrap_or(radius.button);
        let full = force >= Radius::Full.px();
        let revert = saved_own.and_then(|saved| (saved.button_radius != own.button_radius).then_some(ShapeValue::ButtonRadius(saved.button_radius)));
        let row = ShapeRow { key: ShapeKey::Buttons, label: "Buttons", field: ShapeField::ButtonRadius, help: None, revert };
        let control = ShapeControl::Buttons { number: if full { radius.control } else { force }, full };
        self.shape_row(ui, out, app, row, control, |input| match input {
            ShapeInput::Number(typed) => {
                session_edits(&typed, "Buttons", |v: &Option<f64>| Some(shape_edit(app, ShapeValue::ButtonRadius(Some((*v)? as f32)))))
            }
            ShapeInput::Full => {
                let next = if full { radius.control } else { Radius::Full.px() };
                vec![SessionEdit::set(shape_edit(app, ShapeValue::ButtonRadius(Some(next))), "Buttons")]
            }
            _ => Vec::new(),
        });
    }

    /// The Edge row: flat or bevel, and for a bevel its width.
    fn edge_row(&self, ui: &mut Ui, out: &mut BasicsOutput, app: Option<&AppId>, own: ShapeSeed, saved_own: Option<ShapeSeed>, force: ShapeSeed) {
        let preset = craft_theme::sizes::builtin(self.size).base.edge;
        let in_force = force.edge.unwrap_or(match preset {
            Edge::Bevel { width, .. } => EdgeSeed::Bevel { width },
            Edge::Flat => EdgeSeed::Flat,
        });
        let start = match preset {
            Edge::Bevel { width, .. } => width,
            Edge::Flat => BEVEL_WIDTH,
        };
        let revert = saved_own.and_then(|saved| (saved.edge != own.edge).then_some(ShapeValue::Edge(saved.edge)));
        let row = ShapeRow { key: ShapeKey::Edge, label: "Edge", field: ShapeField::Edge, help: None, revert };
        let width = match in_force {
            EdgeSeed::Bevel { width } => Some(width),
            EdgeSeed::Flat => None,
        };
        self.shape_row(ui, out, app, row, ShapeControl::Edge { width }, |input| match input {
            ShapeInput::Flat(chosen) => session_edits(&chosen, "Edge", |flat: &bool| {
                Some(shape_edit(app, ShapeValue::Edge(Some(if *flat { EdgeSeed::Flat } else { EdgeSeed::Bevel { width: start } }))))
            }),
            ShapeInput::Number(typed) => session_edits(&typed, "Bevel width", |v: &Option<f64>| {
                Some(shape_edit(app, ShapeValue::Edge(Some(EdgeSeed::Bevel { width: (*v)? as f32 }))))
            }),
            _ => Vec::new(),
        });
    }

    /// The Knob row: round or tab.
    fn knob_row(&self, ui: &mut Ui, out: &mut BasicsOutput, app: Option<&AppId>, own: ShapeSeed, saved_own: Option<ShapeSeed>, force: ShapeSeed) {
        let revert = saved_own.and_then(|saved| (saved.knob != own.knob).then_some(ShapeValue::Knob(saved.knob)));
        let row = ShapeRow {
            key: ShapeKey::Knob,
            label: "Knob",
            field: ShapeField::Knob,
            help: crate::words::shape_help("Knob").map(str::to_owned),
            revert,
        };
        let round = force.knob.unwrap_or(KnobShape::Round) == KnobShape::Round;
        self.shape_row(ui, out, app, row, ShapeControl::Knob { round }, |input| match input {
            ShapeInput::Knob(shown) => session_edits(&shown, "Knob", |v| Some(shape_edit(app, ShapeValue::Knob(Some(*v))))),
            _ => Vec::new(),
        });
    }

    /// The Wells row: square or round.
    fn wells_row(&self, ui: &mut Ui, out: &mut BasicsOutput, app: Option<&AppId>, own: ShapeSeed, saved_own: Option<ShapeSeed>, force: ShapeSeed) {
        let revert = saved_own.and_then(|saved| (saved.wells != own.wells).then_some(ShapeValue::Wells(saved.wells)));
        let row = ShapeRow {
            key: ShapeKey::Wells,
            label: "Wells",
            field: ShapeField::Wells,
            help: crate::words::shape_help("Wells").map(str::to_owned),
            revert,
        };
        let round = force.wells.unwrap_or(WellShape::Square) == WellShape::Round;
        self.shape_row(ui, out, app, row, ShapeControl::Wells { round }, |input| match input {
            ShapeInput::Wells(shown) => session_edits(&shown, "Wells", |v| Some(shape_edit(app, ShapeValue::Wells(Some(*v))))),
            _ => Vec::new(),
        });
    }

    /// The sizes the density preset in force sets, read-only: sizes and spacing are not in themes.
    fn sizes_section(&self, ui: &mut Ui) {
        MemoView::new("craft-theme-editor.basics.sizes", SizesView { size: self.size }, sizes_view).show(ui);
    }

    /// The Icons select: Default, the built-in sets, then the library's packs by name; and the App icons select:
    /// Default (each app's shipped icon), then the library's app-icon sets by name. A pack or set the theme names that
    /// is not installed shows its id with a note.
    fn icons_section(&self, ui: &mut Ui, packs: &[PackEntry], sets: &[AppIconsEntry], out: &mut Vec<SessionEdit>) {
        let pack = self.theme.icon_pack.clone();
        let mut pack_entries = vec![Listed { id: None, name: "Default".to_owned() }];
        for set in IconSet::ALL {
            if let Ok(id) = IconPackId::parse(&format!("{RESERVED_PREFIX}{}", set.id())) {
                pack_entries.push(Listed { id: Some(id), name: set.title().to_owned() });
            }
        }
        for listed in packs {
            pack_entries.push(Listed { id: Some(listed.id.clone()), name: listed.name.clone() });
        }
        if let Some(id) = &pack
            && !pack_entries.iter().any(|entry| entry.id.as_ref() == Some(id))
        {
            pack_entries.push(Listed { id: Some(id.clone()), name: format!("{} (not installed)", id.as_str()) });
        }
        let set = self.theme.app_icons.clone();
        let mut set_entries = vec![Listed { id: None, name: "Default".to_owned() }];
        for listed in sets {
            set_entries.push(Listed { id: Some(listed.id.clone()), name: listed.name.clone() });
        }
        if let Some(id) = &set
            && !sets.iter().any(|listed| listed.id == *id)
        {
            set_entries.push(Listed { id: Some(id.clone()), name: format!("{} (not installed)", id.as_str()) });
        }
        let view = IconsView {
            pack,
            pack_entries,
            pack_help: refusal_message(self.refused, |key| *key == Key::IconPack).map(|message| RowHelp::Refused(message.into())),
            set,
            set_entries,
            set_help: refusal_message(self.refused, |key| *key == Key::AppIcons).map(|message| RowHelp::Refused(message.into())),
            edits: Outbox::new(out),
        };
        MemoView::new("craft-theme-editor.basics.icons", view, icons_view).show(ui);
    }
}

/// The scope line and read-only notice over the form.
#[derive(MemoProps)]
struct HeaderView {
    #[memo_props(hash = "an app id and a contrast")]
    scope: Scope,
    #[memo_props(hash = "a plain enum")]
    modes: Modes,
    #[memo_props(hash = "a plain enum")]
    read_only: Option<ReadOnly>,
}

fn header_view(props: &mut HeaderView, ui: &mut Ui) {
    LayerHeader::new(&props.scope, props.modes, props.read_only).show(ui);
}

/// What an app's Controls field shows, and where its input goes.
#[derive(MemoProps)]
struct ControlsView<'a> {
    #[memo_props(hash = "a plain enum")]
    controls: ControlDerivation,
    help: RowHelp,
    editable: bool,
    picked: Outbox<'a, EditEvents<ControlDerivation>>,
}

fn controls_view(props: &mut ControlsView<'_>, ui: &mut Ui) {
    let ControlsView { controls, help, editable, picked } = props;
    let entries = [Entry::new(ControlDerivation::Preserve, "same"), Entry::new(ControlDerivation::Distinct, "distinct")];
    Stack::new().fill_width().enabled(*editable).show(ui, |ui, _| {
        Field::new("Controls".to_owned()).help(help.help()).show(ui, |ui, _| {
            let shown = Segmented::new("Controls", Bind::given(*controls), &entries)
                .tooltip("How this app's controls take their fill from the theme's")
                .show(ui);
            if !shown.events.is_empty() {
                picked.send(shown.events);
            }
        });
    });
}

/// What a seed row shows, and where its input goes.
#[derive(MemoProps)]
struct SeedRow<'a> {
    #[memo_props(hash = "a plain enum")]
    seed: Seed,
    /// The seed colour in the shown mode.
    color: Rgba,
    /// The 12 steps of its scale.
    steps: [Rgba; 12],
    /// The failing contrast pairs it drives, as `fg / bg`.
    failing: Vec<String>,
    /// How many roles it drives, and which roles it would drive were they not set by hand.
    drives: usize,
    by_hand: Vec<String>,
    /// Whether the row is the selection.
    on: bool,
    /// Whether the seed differs from the saved theme.
    changed: bool,
    editable: bool,
    /// Whether the seed is read-only because an app is in scope, which the row says with a lock.
    locked: bool,
    input: Outbox<'a, SeedInput>,
}

/// What the user did in a seed row.
enum SeedInput {
    /// The well's colour moved.
    Picked(EditEvents<PickedColor>),
    /// The row's button was clicked.
    Selected,
    /// Let the seed drive all: its menu row was picked.
    DriveAll,
}

/// The row of a seed's context menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct DriveAllRow;

fn seed_row(props: &mut SeedRow<'_>, ui: &mut Ui) {
    let SeedRow { seed, color, steps, failing, drives, by_hand, on, changed, editable, locked, input } = props;
    let name = crate::code::seed_code(*seed);
    Stack::new().fill_width().gap(Gap::Tight).show(ui, |ui, cx| {
        Row::new().gap(Gap::Item).show(ui, |ui, _| {
            let held = cx.memory::<HeldColor>().of(*color);
            let picked = Stack::new().enabled(*editable).show(ui, |ui, _| ColorPopover::new(name, Bind::bound(held)).show(ui));
            if let Some(picked) = picked.inner
                && !picked.events.is_empty()
            {
                input.send(SeedInput::Picked(picked.events));
            }
            if *locked {
                Icon::new(IconId::new("lock").into()).tooltip(crate::words::SEEDS_LOCKED).show(ui);
            }
            let tip = crate::words::seed_tip(*seed);
            let button = ToggleButton::new(format!("{name} seed"), Bind::given(*on)).painted(name).tooltip(tip).show(ui);
            if button.clicks > 0 {
                input.send(SeedInput::Selected);
            }
            if !by_hand.is_empty() {
                let rows = [MenuRow::Entry(Entry::new(DriveAllRow, crate::words::drive_all(*seed)).enabled(*editable))];
                if show_menu(ui, &format!("{name} seed menu"), &button.response, &rows).is_some() {
                    input.send(SeedInput::DriveAll);
                }
            }
            if *changed {
                Icon::new(IconId::new("circle").into()).tone(Tone::Accent).show(ui);
            }
            let line = Text::new(crate::words::drives_line(*drives, by_hand.len())).role(TypeRole::Caption).shade(Shade::Muted);
            if by_hand.is_empty() {
                line.show(ui);
            } else {
                let lead = if *drives == 0 { format!("{}\n", crate::words::ALL_BY_HAND) } else { String::new() };
                line.tooltip(format!("{lead}{}\n{}", crate::words::BY_HAND, by_hand.join(", "))).show(ui);
            }
            if !failing.is_empty() {
                let shown: Vec<_> = failing.iter().take(BADGE_PAIRS).cloned().collect();
                let more = failing.len().saturating_sub(BADGE_PAIRS);
                let tip = if more == 0 { shown.join("\n") } else { format!("{}\n+{more}", shown.join("\n")) };
                Icon::new(IconId::new("warning").into()).tone(Tone::Warn).tooltip(tip).show(ui);
                Text::new(failing.len().to_string()).role(TypeRole::Caption).shade(Shade::Muted).show(ui);
            }
        });
        // The strip is one table over the row's width: its 12 steps shrink to the column, none is cut.
        let cells: Vec<(Label, Srgba)> =
            steps.iter().enumerate().map(|(at, step)| (Label::from(format!("{name}-{}", at + 1)), Srgba::from(*step))).collect();
        let _ = SwatchTable::new(format!("{name} scale"), &cells).per_row(12).span(true).show_all(ui);
    });
}

/// A field's help line: a hint, or the refusal of its last edit.
#[derive(Clone, MemoProps)]
enum RowHelp {
    Text(Label),
    Refused(Label),
}

impl RowHelp {
    fn help(&self) -> Help {
        match self {
            RowHelp::Text(text) => Help::Text(text.clone()),
            RowHelp::Refused(text) => Help::Status(Tone::Bad, text.clone()),
        }
    }
}

/// What a shape row's control shows.
#[derive(MemoProps)]
enum ShapeControl {
    /// A radius offset tier: the value in force, whether the theme leaves it unset, and the value of a fixed radius
    /// set, which shows read-only.
    Offset { shown: f32, derived: bool, fixed: Option<f32> },
    /// The button radius in points, or Full.
    Buttons { number: f32, full: bool },
    /// Flat, or a bevel of its width.
    Edge { width: Option<f32> },
    /// A round knob, else a tab.
    Knob { round: bool },
    /// Round wells, else square.
    Wells { round: bool },
}

/// What the user did in a shape row.
enum ShapeInput {
    /// A number field's edit: an offset, the button radius or the bevel width.
    Number(EditEvents<Option<f64>>),
    /// The Buttons row's Full toggle was clicked.
    Full,
    /// The Edge row's choice: whether flat.
    Flat(EditEvents<bool>),
    Knob(EditEvents<KnobShape>),
    Wells(EditEvents<WellShape>),
    /// The revert button was clicked.
    Revert,
}

/// What a shape row shows, and where its input goes.
#[derive(MemoProps)]
struct ShapeRowView<'a> {
    label: &'static str,
    help: Option<RowHelp>,
    /// Whether the row differs from the saved theme: it shows the changed mark and the revert.
    changed: bool,
    editable: bool,
    control: ShapeControl,
    input: Outbox<'a, ShapeInput>,
}

fn shape_row_view(props: &mut ShapeRowView<'_>, ui: &mut Ui) {
    let ShapeRowView { label, help, changed, editable, control, input } = props;
    let (label, editable) = (*label, *editable);
    let tip = crate::words::shape_tip(label);
    let mut at = Field::new(label.to_owned());
    if let Some(help) = help {
        at = at.help(help.help());
    }
    let mut reverted = false;
    at.trailing(|ui, _| {
        if *changed {
            Icon::new(IconId::new("circle").into()).tone(Tone::Accent).show(ui);
            reverted = IconButton::new(IconId::new("undo")).label(format!("Revert {label}")).enabled(editable).show(ui).clicks > 0;
        }
    })
    .show(ui, |ui, _| match *control {
        ShapeControl::Offset { fixed: Some(value), .. } => {
            Row::new().gap(Gap::Item).show(ui, |ui, _| {
                Text::new(points(value)).show(ui);
                Icon::new(IconId::new("pin").into()).tooltip("Same at every density").show(ui);
            });
        }
        ShapeControl::Offset { shown, derived, fixed: None } => {
            let typed = NumberField::new(label.to_owned(), Bind::given(Some(f64::from(shown))))
                .unit("pt")
                .derived(derived)
                .enabled(editable)
                .tooltip(tip)
                .show(ui)
                .edit
                .events;
            send_events(input, typed, ShapeInput::Number);
        }
        ShapeControl::Buttons { number, full } => {
            Row::new().gap(Gap::Item).show(ui, |ui, _| {
                let typed = NumberField::new("Buttons".to_owned(), Bind::given(Some(f64::from(number))))
                    .unit("pt")
                    .enabled(editable && !full)
                    .tooltip(tip)
                    .show(ui)
                    .edit
                    .events;
                send_events(input, typed, ShapeInput::Number);
                if ToggleButton::new("Full", Bind::given(full)).enabled(editable).tooltip("Round the buttons into pills").show(ui).clicks > 0 {
                    input.send(ShapeInput::Full);
                }
            });
        }
        ShapeControl::Edge { width } => {
            let entries = [
                Entry::new(true, "Flat").icon(IconSpec::glyph(&ShapeGlyph::EdgeFlat)).description("No raised edge"),
                Entry::new(false, "Bevel").icon(IconSpec::glyph(&ShapeGlyph::EdgeBevel)).description("A raised edge of the bevel width"),
            ];
            Stack::new().fill_width().gap(Gap::Tight).show(ui, |ui, _| {
                let chosen = Segmented::new("Edge", Bind::given(width.is_none()), &entries).enabled(editable).tooltip(tip).show(ui);
                send_events(input, chosen.events, ShapeInput::Flat);
                if let Some(width) = width {
                    let typed = NumberField::new("Bevel width".to_owned(), Bind::given(Some(f64::from(width))))
                        .unit("pt")
                        .enabled(editable)
                        .tooltip("How wide the raised edge is")
                        .show(ui)
                        .edit
                        .events;
                    send_events(input, typed, ShapeInput::Number);
                }
            });
        }
        ShapeControl::Knob { round } => {
            let knobs = [
                Entry::new(KnobShape::Round, "Round").icon(IconSpec::glyph(&ShapeGlyph::KnobRound)).description("A round dot"),
                Entry::new(KnobShape::Tab, "Tab").icon(IconSpec::glyph(&ShapeGlyph::KnobTab)).description("A narrow tab"),
            ];
            let shape = if round { KnobShape::Round } else { KnobShape::Tab };
            let shown = Segmented::new("Knob", Bind::given(shape), &knobs).enabled(editable).tooltip(tip).show(ui);
            send_events(input, shown.events, ShapeInput::Knob);
        }
        ShapeControl::Wells { round } => {
            let wells = [
                Entry::new(WellShape::Square, "Square").icon(IconSpec::glyph(&ShapeGlyph::WellSquare)).description("Rounded-square wells"),
                Entry::new(WellShape::Round, "Round").icon(IconSpec::glyph(&ShapeGlyph::WellRound)).description("Round wells"),
            ];
            let shape = if round { WellShape::Round } else { WellShape::Square };
            let shown = Segmented::new("Wells", Bind::given(shape), &wells).enabled(editable).tooltip(tip).show(ui);
            send_events(input, shown.events, ShapeInput::Wells);
        }
    });
    if reverted {
        input.send(ShapeInput::Revert);
    }
}

/// Sends `events` as `wrap` when there are any.
fn send_events<T>(input: &mut Outbox<'_, ShapeInput>, events: EditEvents<T>, wrap: fn(EditEvents<T>) -> ShapeInput) {
    if !events.is_empty() {
        input.send(wrap(events));
    }
}

/// The density preset whose sizes the Sizes section shows.
#[derive(MemoProps)]
struct SizesView {
    #[memo_props(hash = "a plain enum")]
    size: Size,
}

fn sizes_view(props: &mut SizesView, ui: &mut Ui) {
    let set = craft_theme::sizes::builtin(props.size);
    let base = &set.base;
    let rows = [
        ("Density", set.name.clone()),
        ("Row height", format!("{} pt", base.size.control.md)),
        ("Padding", format!("{} pt", base.space.pad.control)),
        ("Gap", format!("{} pt", base.space.gap.item)),
        ("Icon size", format!("{} pt", base.size.icon.md)),
    ];
    Section::fixed("Sizes")
        .controls(|ui, _| {
            Icon::new(IconId::new("lock").into()).tooltip("Set by density").show(ui);
        })
        .show(ui, |ui, _| {
            FieldGroup::new("Sizes").show(ui, |ui, _| {
                for (label, value) in &rows {
                    Field::new((*label).to_owned()).show(ui, |ui, _| {
                        Text::new(value.clone()).role(TypeRole::Mono).show(ui);
                    });
                }
            });
        });
}

/// One entry of an icons select: a pack or set id (`None` for Default) and its name.
#[derive(MemoProps)]
struct Listed<T: Hash + Sync> {
    #[memo_props(hash = "an id: a string")]
    id: Option<T>,
    name: String,
}

/// What the Icons section shows, and where its edits go.
#[derive(MemoProps)]
struct IconsView<'a> {
    #[memo_props(hash = "an id: a string")]
    pack: Option<IconPackId>,
    pack_entries: Vec<Listed<IconPackId>>,
    pack_help: Option<RowHelp>,
    #[memo_props(hash = "an id: a string")]
    set: Option<AppIconSetId>,
    set_entries: Vec<Listed<AppIconSetId>>,
    set_help: Option<RowHelp>,
    edits: Outbox<'a, SessionEdit>,
}

fn icons_view(props: &mut IconsView<'_>, ui: &mut Ui) {
    let IconsView { pack, pack_entries, pack_help, set, set_entries, set_help, edits } = props;
    Section::fixed("Icons").show(ui, |ui, _| {
        let entries: Vec<_> = pack_entries.iter().map(|listed| Entry::new(listed.id.clone(), listed.name.clone())).collect();
        let mut field = Field::new("Icons".to_owned());
        if let Some(help) = pack_help {
            field = field.help(help.help());
        }
        field.show(ui, |ui, _| {
            let shown =
                Select::new("Icons", Bind::given(pack.clone()), &entries).tooltip("The pack the theme draws toolbar and menu icons from").show(ui);
            for edit in session_edits(&shown.events, "Icons", |v: &Option<IconPackId>| Some(Edit::SetMeta(Meta::IconPack(v.clone())))) {
                edits.send(edit);
            }
        });
        let entries: Vec<_> = set_entries.iter().map(|listed| Entry::new(listed.id.clone(), listed.name.clone())).collect();
        let mut field = Field::new("App icons".to_owned());
        if let Some(help) = set_help {
            field = field.help(help.help());
        }
        field.show(ui, |ui, _| {
            let shown =
                Select::new("App icons", Bind::given(set.clone()), &entries).tooltip("The set the theme draws each app's own icon from").show(ui);
            for edit in session_edits(&shown.events, "App icons", |v: &Option<AppIconSetId>| Some(Edit::SetMeta(Meta::AppIcons(v.clone())))) {
                edits.send(edit);
            }
        });
    });
}

/// The key of a shape field of the theme (`app` is `None`) or of an app's own shape.
fn shape_key(app: Option<&AppId>, field: ShapeField) -> Key {
    match app {
        None => Key::Shape(field),
        Some(id) => Key::AppShape(id.clone(), field),
    }
}

/// The edit of a shape field of the theme (`app` is `None`) or of an app's own shape.
fn shape_edit(app: Option<&AppId>, value: ShapeValue) -> Edit {
    match app {
        None => Edit::SetShape(value),
        Some(id) => Edit::SetAppShape { app: id.clone(), value },
    }
}

/// What `theme` (or `app`'s section of it) sets for the shape field `key`, in words; a field it leaves unset takes the
/// density preset's value.
pub(crate) fn field_words(theme: &ThemeDef, app: Option<&AppId>, key: ShapeKey) -> String {
    let own = own_shape(theme, app);
    let set = match key {
        ShapeKey::Buttons => own.button_radius.map(points),
        ShapeKey::Edge => own.edge.map(|edge| match edge {
            EdgeSeed::Flat => "flat".to_owned(),
            EdgeSeed::Bevel { width } => format!("bevel {width}"),
        }),
        ShapeKey::Knob => own.knob.map(|knob| format!("{knob:?}").to_lowercase()),
        ShapeKey::Wells => own.wells.map(|wells| format!("{wells:?}").to_lowercase()),
        tier => TIERS
            .iter()
            .find(|candidate| candidate.key == tier)
            .and_then(|tier| (tier.get)(&own.radius_offset.unwrap_or_default()))
            .map(|offset| format!("{offset:+}")),
    };
    set.unwrap_or_else(|| "density preset".to_owned())
}
