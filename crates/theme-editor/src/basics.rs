//! The Basics panel: the theme's six seeds with their scales, its shape, the read-only sizes and its icon sets, each
//! edited as the session's edits. Name, variants and contrast intent belong to Theme Info.

use crate::editing::{HeldColor, LayerHeader, ReadOnly, Refusal, color_edits, refusal_help, session_edits};
use crate::scope::{ModeLink, Modes, Scope, seed_edit};
use crate::selection::{Selection, ShapeKey};
use crate::session::SessionEdit;
use craft_behavior::IconId;
use craft_color_ui::ui::ColorPopover;
use craft_theme::edit::{Edit, Key, Meta, Seed, ShapeField, ShapeValue, Value, read};
use craft_theme::graph::DependencyGraph;
use craft_theme::variant::Tone;
use craft_theme::{
    AppIconSetId, AppId, ControlDerivation, Edge, EdgeSeed, Explained, IconPackId, KnobShape, Mode, RESERVED_PREFIX, Radius, RadiusOffset, RadiusSet,
    Rgba, ShapeSeed, Size, Srgba, StatusKind, ThemeDef, WellShape,
};
use craft_theme_store::{AppIconsEntry, PackEntry};
use craft_ui::buttons::{Button, IconButton, ToggleButton};
use craft_ui::choice::{Segmented, Swatch};
use craft_ui::contract::{Bind, Entry, Gap, Pattern, Props, Scroll, Show as _, ShowContainer as _};
use craft_ui::display::{Icon, Shade, Text};
use craft_ui::form::{Field, FieldGroup, Help};
use craft_ui::layout_components::{Row, Stack};
use craft_ui::pickers::Select;
use craft_ui::primitives::IconSet;
use craft_ui::runtime::memory::Remember as _;
use craft_ui::sections::Section;
use craft_ui::style::TypeRole;
use craft_ui::text::NumberField;
use egui::Ui;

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
        let form = Form { theme, explained, mode, size, refused, saved, link, selected, editable: read_only.is_none() };
        let mut out = BasicsOutput::default();
        Stack::new().fill().scroll(Scroll::vertical()).gap(Gap::Section).show(ui, |ui, _| {
            LayerHeader::new(scope, Modes::of(link, theme.variants.mode_for(mode)), read_only).show(ui);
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
    pub(crate) selected: Option<&'a Selection>,
    /// Whether the session takes edits; controls outside a disabled stack follow it.
    pub(crate) editable: bool,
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
    /// A field labelled `label` showing the values `shows` accepts, with the refusal of one of them as its help line,
    /// else `help`.
    pub(crate) fn field<R>(&self, ui: &mut Ui, label: &str, help: Option<Help>, shows: impl Fn(&Key) -> bool, mut body: impl FnMut(&mut Ui) -> R) {
        let mut field = Field::new(label.to_owned());
        if let Some(help) = refusal_help(self.refused, shows).or(help) {
            field = field.help(help);
        }
        field.show(ui, |ui, _| body(ui));
    }

    /// The section of `app`, shown only in its scope: how its controls derive from the theme's. Its shape is the Shape
    /// section's rows, which write the app's values over the theme's.
    fn app_section(&self, ui: &mut Ui, out: &mut BasicsOutput, app: &AppId) {
        let controls = self.theme.apps.get(app).map_or(ControlDerivation::default(), |section| section.controls);
        let entries = [Entry::new(ControlDerivation::Preserve, "same"), Entry::new(ControlDerivation::Distinct, "distinct")];
        Section::fixed(app.as_str().to_owned()).show(ui, |ui, _| {
            Stack::new().fill_width().enabled(self.editable).show(ui, |ui, _| {
                self.field(
                    ui,
                    "Controls",
                    Some(Help::Text(CONTROLS_HELP.into())),
                    |key| *key == Key::AppControls(app.clone()),
                    |ui| {
                        let shown = Segmented::new("Controls", Bind::given(controls), &entries).show(ui);
                        out.edits.extend(session_edits(&shown.events, "Controls", |c| Some(Edit::SetAppControls { app: app.clone(), controls: *c })));
                    },
                );
            });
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
    /// contrast badge.
    fn seeds_section(&self, ui: &mut Ui, out: &mut BasicsOutput) {
        let (theme, mode) = (self.theme, self.theme.variants.mode_for(self.mode));
        let modes = Modes::of(self.link, mode);
        let graph = DependencyGraph::from_explained(self.explained);
        Section::fixed("Seeds").show(ui, |ui, _| {
            Stack::new().fill_width().gap(Gap::Tight).show(ui, |ui, _| {
                for seed in Seed::ALL {
                    let name = seed_name(seed);
                    let current = seed_color(theme, mode, seed);
                    let failing = self.failing_pairs(&graph, seed);
                    Row::new().gap(Gap::Item).show(ui, |ui, cx| {
                        let held = cx.memory::<HeldColor>().of(current);
                        let picked = Stack::new().enabled(self.editable).show(ui, |ui, _| ColorPopover::new(name, Bind::bound(held)).show(ui));
                        if let Some(picked) = picked.inner {
                            out.edits.extend(color_edits(&picked.events, &format!("{name} seed"), |color| seed_edit(theme, modes, seed, color)));
                        }
                        let on = matches!(self.selected, Some(Selection::Seed(s)) if *s == seed);
                        let row = ToggleButton::new(format!("{name} seed"), Bind::given(on)).painted(name).show(ui);
                        if row.clicks > 0 {
                            out.select = Some(Selection::Seed(seed));
                        }
                        if self.seed_changed(seed) {
                            Icon::new(IconId::new("circle").into()).tone(Tone::Accent).show(ui);
                        }
                        self.scale_strip(ui, seed);
                        if !failing.is_empty() {
                            let shown: Vec<_> = failing.iter().take(BADGE_PAIRS).cloned().collect();
                            let more = failing.len().saturating_sub(BADGE_PAIRS);
                            let tip = if more == 0 { shown.join("\n") } else { format!("{}\n+{more}", shown.join("\n")) };
                            Icon::new(IconId::new("warning").into()).tone(Tone::Warn).tooltip(tip).show(ui);
                            Text::new(failing.len().to_string()).role(TypeRole::Caption).shade(Shade::Muted).show(ui);
                        }
                    });
                }
            });
        });
    }

    /// The 12 steps of `seed`'s scale in the shown mode.
    fn scale_strip(&self, ui: &mut Ui, seed: Seed) {
        let ramps = &self.explained.ramps;
        let ramp = match seed {
            Seed::Neutral => &ramps.neutral,
            Seed::Accent => &ramps.accent,
            Seed::Good => ramps.status.get(StatusKind::Good),
            Seed::Warn => ramps.status.get(StatusKind::Warn),
            Seed::Bad => ramps.status.get(StatusKind::Bad),
            Seed::Info => ramps.status.get(StatusKind::Info),
        };
        let code = seed_name(seed).to_lowercase();
        Row::new().gap(Gap::None).show(ui, |ui, _| {
            for step in 1..=12 {
                Swatch::new(format!("{code}-{step}"), Srgba::from(ramp.step(step))).id_salt(step).show(ui);
            }
        });
    }

    /// The Shape section of the theme (`app` is `None`) or of the app's own shape, titled `title`: one row per field of
    /// plan section 7. A row not set shows the value in force; a row that differs from the saved theme shows the
    /// changed mark and a revert.
    pub(crate) fn shape_section(&self, ui: &mut Ui, out: &mut BasicsOutput, app: Option<&AppId>, title: &str) {
        let own = own_shape(self.theme, app);
        let saved_own = self.saved.map(|saved| own_shape(saved, app));
        let force = self.theme.shape_for(app).unwrap_or(NO_SHAPE);
        let fixed = force.radius;
        let offsets = force.radius_offset.unwrap_or_default();
        let mut convert = false;
        Section::fixed(title.to_owned())
            .controls(|ui, _| {
                convert = fixed.is_some() && Button::new("Use Offsets").enabled(self.editable).show(ui).clicks > 0;
            })
            .show(ui, |ui, _| {
                FieldGroup::new(title.to_owned()).show(ui, |ui, _| {
                    for tier in &TIERS {
                        self.offset_row(ui, out, app, tier, own, saved_own, fixed, offsets);
                    }
                    self.buttons_row(ui, out, app, own, saved_own, fixed);
                    self.edge_row(ui, out, app, own, saved_own, force);
                    self.knob_row(ui, out, app, own, saved_own, force);
                    self.wells_row(ui, out, app, own, saved_own, force);
                });
            });
        if let (true, Some(set)) = (convert, fixed) {
            out.edits.push(SessionEdit::set(self.use_offsets(app, set), "Use Offsets"));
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

    /// One row: `row`'s label and control, then the changed mark and the revert when the row differs from the saved
    /// theme. An edit selects the row's key.
    fn shape_row(
        &self,
        ui: &mut Ui,
        out: &mut BasicsOutput,
        app: Option<&AppId>,
        row: ShapeRow,
        mut control: impl FnMut(&mut Ui, &mut Vec<SessionEdit>) -> bool,
    ) {
        let ShapeRow { key, label, field, help, revert } = row;
        let wanted = shape_key(app, field);
        let mut reverted = false;
        let mut edited = false;
        let mut at = Field::new(label.to_owned());
        if let Some(help) = refusal_help(self.refused, |k| *k == wanted).or(help.map(|text| Help::Text(text.into()))) {
            at = at.help(help);
        }
        let changed = revert.is_some();
        at.trailing(|ui, _| {
            if changed {
                Icon::new(IconId::new("circle").into()).tone(Tone::Accent).show(ui);
                reverted = IconButton::new(IconId::new("undo")).label(format!("Revert {label}")).enabled(self.editable).show(ui).clicks > 0;
            }
        })
        .show(ui, |ui, _| edited = control(ui, &mut out.edits));
        if reverted && let Some(value) = revert {
            out.edits.push(SessionEdit::set(shape_edit(app, value), format!("Revert {label}")));
        }
        if edited || reverted {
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
        let help = {
            let at = |size: Size| {
                let base = fixed.map_or_else(|| (tier.preset)(&craft_theme::sizes::builtin(size).base.radius), |set| (tier.preset)(&set));
                points((base + shown).max(0.0))
            };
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
        let row = ShapeRow { key: tier.key, label: tier.label, field: ShapeField::RadiusOffset, help: Some(help), revert };
        if let Some(radius) = fixed {
            let value = points((tier.preset)(&radius));
            self.shape_row(ui, out, app, ShapeRow { help: None, revert: None, ..row }, |ui, _| {
                Row::new().gap(Gap::Item).show(ui, |ui, _| {
                    Text::new(value.clone()).show(ui);
                    Icon::new(IconId::new("pin").into()).tooltip("Same at every density").show(ui);
                });
                false
            });
            return;
        }
        self.shape_row(ui, out, app, row, |ui, sink| {
            let typed = NumberField::new(tier.label.to_owned(), Bind::given(Some(f64::from(shown))))
                .unit("pt")
                .derived(set.is_none())
                .enabled(self.editable)
                .show(ui)
                .edit
                .events;
            let edits = session_edits(&typed, tier.label, |v: &Option<f64>| {
                let mut offset = own_offset;
                (tier.put)(&mut offset, Some((*v)? as f32));
                Some(shape_edit(app, ShapeValue::RadiusOffset(Some(offset))))
            });
            let edited = !edits.is_empty();
            sink.extend(edits);
            edited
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
        self.shape_row(ui, out, app, row, |ui, sink| {
            let mut edited = false;
            Row::new().gap(Gap::Item).show(ui, |ui, _| {
                let number = if full { radius.control } else { force };
                let typed = NumberField::new("Buttons".to_owned(), Bind::given(Some(f64::from(number))))
                    .unit("pt")
                    .enabled(self.editable && !full)
                    .show(ui)
                    .edit
                    .events;
                let edits = session_edits(&typed, "Buttons", |v: &Option<f64>| Some(shape_edit(app, ShapeValue::ButtonRadius(Some((*v)? as f32)))));
                edited |= !edits.is_empty();
                sink.extend(edits);
                let toggle = ToggleButton::new("Full", Bind::given(full)).enabled(self.editable).show(ui);
                if toggle.clicks > 0 {
                    let next = if full { radius.control } else { Radius::Full.px() };
                    sink.push(SessionEdit::set(shape_edit(app, ShapeValue::ButtonRadius(Some(next))), "Buttons"));
                    edited = true;
                }
            });
            edited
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
        let flat = matches!(in_force, EdgeSeed::Flat);
        let entries = [Entry::new(true, "Flat"), Entry::new(false, "Bevel")];
        self.shape_row(ui, out, app, row, |ui, sink| {
            let mut edited = false;
            Stack::new().fill_width().gap(Gap::Tight).show(ui, |ui, _| {
                let chosen = Segmented::new("Edge", Bind::given(flat), &entries).enabled(self.editable).show(ui);
                let edits = session_edits(&chosen.events, "Edge", |flat: &bool| {
                    Some(shape_edit(app, ShapeValue::Edge(Some(if *flat { EdgeSeed::Flat } else { EdgeSeed::Bevel { width: start } }))))
                });
                edited |= !edits.is_empty();
                sink.extend(edits);
                if let EdgeSeed::Bevel { width } = in_force {
                    let typed = NumberField::new("Bevel width".to_owned(), Bind::given(Some(f64::from(width))))
                        .unit("pt")
                        .enabled(self.editable)
                        .show(ui)
                        .edit
                        .events;
                    let edits = session_edits(&typed, "Bevel width", |v: &Option<f64>| {
                        Some(shape_edit(app, ShapeValue::Edge(Some(EdgeSeed::Bevel { width: (*v)? as f32 }))))
                    });
                    edited |= !edits.is_empty();
                    sink.extend(edits);
                }
            });
            edited
        });
    }

    /// The Knob row: round or tab.
    fn knob_row(&self, ui: &mut Ui, out: &mut BasicsOutput, app: Option<&AppId>, own: ShapeSeed, saved_own: Option<ShapeSeed>, force: ShapeSeed) {
        let knobs = [Entry::new(KnobShape::Round, "Round"), Entry::new(KnobShape::Tab, "Tab")];
        let revert = saved_own.and_then(|saved| (saved.knob != own.knob).then_some(ShapeValue::Knob(saved.knob)));
        let row = ShapeRow { key: ShapeKey::Knob, label: "Knob", field: ShapeField::Knob, help: None, revert };
        self.shape_row(ui, out, app, row, |ui, sink| {
            let shown = Segmented::new("Knob", Bind::given(force.knob.unwrap_or(KnobShape::Round)), &knobs).enabled(self.editable).show(ui);
            let edits = session_edits(&shown.events, "Knob", |v| Some(shape_edit(app, ShapeValue::Knob(Some(*v)))));
            let edited = !edits.is_empty();
            sink.extend(edits);
            edited
        });
    }

    /// The Wells row: square or round.
    fn wells_row(&self, ui: &mut Ui, out: &mut BasicsOutput, app: Option<&AppId>, own: ShapeSeed, saved_own: Option<ShapeSeed>, force: ShapeSeed) {
        let wells = [Entry::new(WellShape::Square, "Square"), Entry::new(WellShape::Round, "Round")];
        let revert = saved_own.and_then(|saved| (saved.wells != own.wells).then_some(ShapeValue::Wells(saved.wells)));
        let row = ShapeRow { key: ShapeKey::Wells, label: "Wells", field: ShapeField::Wells, help: None, revert };
        self.shape_row(ui, out, app, row, |ui, sink| {
            let shown = Segmented::new("Wells", Bind::given(force.wells.unwrap_or(WellShape::Square)), &wells).enabled(self.editable).show(ui);
            let edits = session_edits(&shown.events, "Wells", |v| Some(shape_edit(app, ShapeValue::Wells(Some(*v)))));
            let edited = !edits.is_empty();
            sink.extend(edits);
            edited
        });
    }

    /// The sizes the density preset in force sets, read-only: sizes and spacing are not in themes.
    fn sizes_section(&self, ui: &mut Ui) {
        let set = craft_theme::sizes::builtin(self.size);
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

    /// The Icons select: Default, the built-in sets, then the library's packs by name; and the App icons select:
    /// Default (each app's shipped icon), then the library's app-icon sets by name. A pack or set the theme names that
    /// is not installed shows its id with a note.
    fn icons_section(&self, ui: &mut Ui, packs: &[PackEntry], sets: &[AppIconsEntry], out: &mut Vec<SessionEdit>) {
        let pack = self.theme.icon_pack.clone();
        let mut entries = vec![Entry::new(None, "Default")];
        for set in IconSet::ALL {
            if let Ok(id) = IconPackId::parse(&format!("{RESERVED_PREFIX}{}", set.id())) {
                entries.push(Entry::new(Some(id), set.title()));
            }
        }
        for listed in packs {
            entries.push(Entry::new(Some(listed.id.clone()), listed.name.clone()));
        }
        if let Some(id) = &pack
            && !entries.iter().any(|entry| entry.value().is_some_and(|value| value.as_ref() == Some(id)))
        {
            entries.push(Entry::new(Some(id.clone()), format!("{} (not installed)", id.as_str())));
        }
        Section::fixed("Icons").show(ui, |ui, _| {
            self.field(
                ui,
                "Icons",
                None,
                |key| *key == Key::IconPack,
                |ui| {
                    let shown = Select::new("Icons", Bind::given(pack.clone()), &entries).show(ui);
                    out.extend(session_edits(&shown.events, "Icons", |v: &Option<IconPackId>| Some(Edit::SetMeta(Meta::IconPack(v.clone())))));
                },
            );
            let set = self.theme.app_icons.clone();
            let mut entries = vec![Entry::new(None, "Default")];
            for listed in sets {
                entries.push(Entry::new(Some(listed.id.clone()), listed.name.clone()));
            }
            if let Some(id) = &set
                && !sets.iter().any(|listed| listed.id == *id)
            {
                entries.push(Entry::new(Some(id.clone()), format!("{} (not installed)", id.as_str())));
            }
            self.field(
                ui,
                "App icons",
                None,
                |key| *key == Key::AppIcons,
                |ui| {
                    let shown = Select::new("App icons", Bind::given(set.clone()), &entries).show(ui);
                    out.extend(session_edits(&shown.events, "App icons", |v: &Option<AppIconSetId>| Some(Edit::SetMeta(Meta::AppIcons(v.clone())))));
                },
            );
        });
    }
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

/// A seed's name in the form.
fn seed_name(seed: Seed) -> &'static str {
    match seed {
        Seed::Neutral => "Neutral",
        Seed::Accent => "Accent",
        Seed::Good => "Good",
        Seed::Warn => "Warn",
        Seed::Bad => "Bad",
        Seed::Info => "Info",
    }
}
