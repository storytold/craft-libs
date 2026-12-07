//! The Basics panel: the theme's name, variants and contrast intent, its six seeds, its shape and its icon set, each
//! edited as the session's edits.

use crate::editing::{HeldColor, LayerHeader, ReadOnly, Refusal, color_edits, refusal_help, session_edits};
use crate::scope::{Modes, Scope};
use crate::session::SessionEdit;
use craft_color_ui::ui::ColorPopover;
use craft_theme::edit::{Edit, Key, Meta, Seed, ShapeField, ShapeValue, Value, read, seed_of};
use craft_theme::{
    AppIconSetId, AppId, ContrastIntent, Edge, EdgeSeed, Explained, IconPackId, KnobShape, Mode, RESERVED_PREFIX, RadiusOffset, RadiusSet, Rgba,
    ShapeSeed, Size, ThemeDef, Variants, WellShape,
};
use craft_theme_store::{AppIconsEntry, PackEntry};
use craft_ui::choice::{Checkbox, Segmented};
use craft_ui::contract::{Bind, Entry, Gap, Pattern, Props, Scroll, Show as _, ShowContainer as _};
use craft_ui::form::{Field, Help};
use craft_ui::layout_components::{Row, Stack};
use craft_ui::pickers::Select;
use craft_ui::primitives::IconSet;
use craft_ui::runtime::memory::Remember as _;
use craft_ui::sections::Section;
use craft_ui::text::{NumberField, TextField};
use egui::Ui;

/// The width a bevel starts at when the Size preset has no bevel to start from.
const BEVEL_WIDTH: f32 = 1.0;

/// A shape value the theme sets, or leaves to the Size preset.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Own {
    Preset,
    Custom,
}

/// The edge style choices.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum EdgeChoice {
    Preset,
    Flat,
    Bevel,
}

/// The theme's basics as a form: name, variants and contrast intent; each seed with its "This mode only" box and the
/// number of pins that override it; the shape; the icon set. Every edit comes out as session edits; the fields show
/// the theme given, so a host that gives the running gesture's value shows the gesture.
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
}

impl<'a> Basics<'a> {
    /// The basics of `theme`, with the pins `explained` (its committed draft explained) applies, edited in `scope` and shown in `mode`,
    /// with the Size preset `size` as the shape a theme value replaces.
    pub fn new(theme: &'a ThemeDef, explained: &'a Explained, scope: &'a Scope, mode: Mode, size: Size) -> Self {
        Basics { theme, explained, scope, mode, size, read_only: None, refused: None, packs: &[], app_icon_sets: &[] }
    }

    /// Shows the form across the room offered, scrolling. Returns the edits made in this pass.
    pub fn show(self, ui: &mut Ui) -> Vec<SessionEdit> {
        let Basics { theme, explained, scope, mode, size, read_only, refused, packs, app_icon_sets } = self;
        let form = Form { theme, explained, mode, size, refused };
        let mut out = Vec::new();
        Stack::new().fill().scroll(Scroll::vertical()).gap(Gap::Section).show(ui, |ui, _| {
            LayerHeader::new(scope, Modes::One(theme.variants.mode_for(mode)), read_only).show(ui);
            Stack::new().fill_width().gap(Gap::Section).enabled(read_only.is_none()).show(ui, |ui, _| {
                form.theme_section(ui, &mut out);
                form.seeds_section(ui, &mut out);
                form.shape_section(ui, &mut out, None, "Shape");
                form.icons_section(ui, packs, app_icon_sets, &mut out);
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

    fn theme_section(&self, ui: &mut Ui, out: &mut Vec<SessionEdit>) {
        let theme = self.theme;
        Section::fixed("Theme").show(ui, |ui, _| {
            self.field(
                ui,
                "Name",
                None,
                |key| *key == Key::Name,
                |ui| {
                    let shown = TextField::new("Name", Bind::given(theme.name.clone())).show(ui);
                    out.extend(session_edits(&shown.events, "Rename", |name: &String| Some(Edit::SetMeta(Meta::Name(name.clone())))));
                },
            );
            let variants =
                [Entry::new(Variants::Both, "Both"), Entry::new(Variants::LightOnly, "Light only"), Entry::new(Variants::DarkOnly, "Dark only")];
            self.field(
                ui,
                "Variants",
                None,
                |key| *key == Key::Variants,
                |ui| {
                    let shown = Segmented::new("Variants", Bind::given(theme.variants), &variants).show(ui);
                    out.extend(session_edits(&shown.events, "Variants", |v| Some(Edit::SetMeta(Meta::Variants(*v)))));
                },
            );
            let intents = [Entry::new(ContrastIntent::Standard, "Standard"), Entry::new(ContrastIntent::Low, "Low")];
            self.field(
                ui,
                "Contrast intent",
                None,
                |key| *key == Key::ContrastIntent,
                |ui| {
                    let shown = Segmented::new("Contrast intent", Bind::given(theme.contrast_intent), &intents).show(ui);
                    out.extend(session_edits(&shown.events, "Contrast intent", |v| Some(Edit::SetMeta(Meta::ContrastIntent(*v)))));
                },
            );
        });
    }

    /// The pins of the explanation whose token derives from `seed`'s ramp.
    fn pins_over(&self, seed: Seed) -> usize {
        self.explained.colors.iter().filter(|origin| origin.pin.is_some() && seed_of(origin.source) == Some(seed)).count()
    }

    fn seeds_section(&self, ui: &mut Ui, out: &mut Vec<SessionEdit>) {
        let (theme, mode) = (self.theme, self.theme.variants.mode_for(self.mode));
        Section::fixed("Seeds").show(ui, |ui, _| {
            for seed in Seed::ALL {
                let name = seed_name(seed);
                let color = |key: Key| match read(theme, &key) {
                    Some(Value::Color(color)) => Some(color),
                    _ => None,
                };
                let own = color(Key::ModeSeed(mode, seed));
                let current = own.or_else(|| color(Key::Seed(seed))).unwrap_or(Rgba::rgb(0, 0, 0));
                let help = match self.pins_over(seed) {
                    0 => None,
                    1 => Some(Help::Text("1 pin overrides this seed".into())),
                    n => Some(Help::Text(format!("{n} pins override this seed").into())),
                };
                let shows = |key: &Key| matches!(key, Key::Seed(s) | Key::ModeSeed(_, s) if *s == seed);
                self.field(ui, name, help, shows, |ui| {
                    Row::new().gap(Gap::Item).show(ui, |ui, cx| {
                        let picked = ColorPopover::new(name, Bind::bound(cx.memory::<HeldColor>().of(current))).show(ui);
                        out.extend(color_edits(&picked.events, &format!("{name} seed"), |color| match own {
                            Some(_) => Edit::SetModeSeed { mode, seed, color: Some(color) },
                            None => Edit::SetSeed { seed, color },
                        }));
                        let boxed = Checkbox::new(Bind::given(own.is_some())).label("This mode only").show(ui);
                        out.extend(session_edits(&boxed.events, "This mode only", |on: &bool| {
                            Some(Edit::SetModeSeed { mode, seed, color: on.then_some(current) })
                        }));
                    });
                });
            }
        });
    }

    /// The Shape section of the theme (`app` is `None`) or of the app's own shape, titled `title`.
    pub(crate) fn shape_section(&self, ui: &mut Ui, out: &mut Vec<SessionEdit>, app: Option<&AppId>, title: &str) {
        let shape = match app {
            None => self.theme.shape,
            Some(id) => self.theme.apps.get(id).and_then(|a| a.shape),
        };
        let preset = &craft_theme::sizes::builtin(self.size).base;
        let owns = |own: bool| if own { Own::Custom } else { Own::Preset };
        let custom = [Entry::new(Own::Preset, "Preset"), Entry::new(Own::Custom, "Custom")];
        let at = |field: ShapeField| {
            let wanted = shape_key(app, field);
            move |key: &Key| *key == wanted
        };
        Section::fixed(title.to_owned()).show(ui, |ui, _| {
            let radius = shape.and_then(|s| s.radius);
            self.field(ui, "Radius set", None, at(ShapeField::Radius), |ui| {
                Stack::new().fill_width().gap(Gap::Tight).show(ui, |ui, _| {
                    let chosen = Segmented::new("Radius set", Bind::given(owns(radius.is_some())), &custom).show(ui);
                    out.extend(session_edits(&chosen.events, "Radius set", |own| {
                        Some(shape_edit(app, ShapeValue::Radius((*own == Own::Custom).then_some(preset.radius))))
                    }));
                    if let Some(set) = radius {
                        for (label, get, put) in RADII {
                            let typed = number(ui, label, get(&set));
                            out.extend(session_edits(&typed, "Radius set", |v: &Option<f64>| {
                                let mut set = set;
                                put(&mut set, (*v)? as f32);
                                Some(shape_edit(app, ShapeValue::Radius(Some(set))))
                            }));
                        }
                    }
                });
            });
            let offset = shape.and_then(|s| s.radius_offset);
            self.field(ui, "Radius offset", None, at(ShapeField::RadiusOffset), |ui| {
                Stack::new().fill_width().gap(Gap::Tight).show(ui, |ui, _| {
                    let chosen = Segmented::new("Radius offset", Bind::given(owns(offset.is_some())), &custom).show(ui);
                    out.extend(session_edits(&chosen.events, "Radius offset", |own| {
                        Some(shape_edit(app, ShapeValue::RadiusOffset((*own == Own::Custom).then_some(RadiusOffset::default()))))
                    }));
                    if let Some(offset) = offset {
                        for (label, get, put) in OFFSETS {
                            let typed = number(ui, label, get(&offset));
                            out.extend(session_edits(&typed, "Radius offset", |v: &Option<f64>| {
                                let mut offset = offset;
                                put(&mut offset, (*v)? as f32);
                                Some(shape_edit(app, ShapeValue::RadiusOffset(Some(offset))))
                            }));
                        }
                    }
                });
            });
            let button = shape.and_then(|s| s.button_radius);
            self.field(ui, "Button radius", None, at(ShapeField::ButtonRadius), |ui| {
                Stack::new().fill_width().gap(Gap::Tight).show(ui, |ui, _| {
                    let in_force = radius.unwrap_or(preset.radius).button;
                    let chosen = Segmented::new("Button radius", Bind::given(owns(button.is_some())), &custom).show(ui);
                    out.extend(session_edits(&chosen.events, "Button radius", |own| {
                        Some(shape_edit(app, ShapeValue::ButtonRadius((*own == Own::Custom).then_some(in_force))))
                    }));
                    if let Some(button) = button {
                        let typed = number(ui, "Button", button);
                        out.extend(session_edits(&typed, "Button radius", |v: &Option<f64>| {
                            Some(shape_edit(app, ShapeValue::ButtonRadius(Some((*v)? as f32))))
                        }));
                    }
                });
            });
            self.edge_field(ui, out, preset.edge, app, shape);
            let knobs = [Entry::new(None, "Preset"), Entry::new(Some(KnobShape::Round), "Round"), Entry::new(Some(KnobShape::Tab), "Tab")];
            self.field(ui, "Knob", None, at(ShapeField::Knob), |ui| {
                let shown = Segmented::new("Knob", Bind::given(shape.and_then(|s| s.knob)), &knobs).show(ui);
                out.extend(session_edits(&shown.events, "Knob", |v| Some(shape_edit(app, ShapeValue::Knob(*v)))));
            });
            let wells = [Entry::new(None, "Preset"), Entry::new(Some(WellShape::Square), "Square"), Entry::new(Some(WellShape::Round), "Round")];
            self.field(ui, "Wells", None, at(ShapeField::Wells), |ui| {
                let shown = Segmented::new("Wells", Bind::given(shape.and_then(|s| s.wells)), &wells).show(ui);
                out.extend(session_edits(&shown.events, "Wells", |v| Some(shape_edit(app, ShapeValue::Wells(*v)))));
            });
        });
    }

    /// The edge style and, for a bevel, its width. A bevel starts at the Size preset's width when the preset has one.
    fn edge_field(&self, ui: &mut Ui, out: &mut Vec<SessionEdit>, preset: Edge, app: Option<&AppId>, shape: Option<ShapeSeed>) {
        let edge = shape.and_then(|s| s.edge);
        let choice = match edge {
            None => EdgeChoice::Preset,
            Some(EdgeSeed::Flat) => EdgeChoice::Flat,
            Some(EdgeSeed::Bevel { .. }) => EdgeChoice::Bevel,
        };
        let start = match preset {
            Edge::Bevel { width, .. } => width,
            Edge::Flat => BEVEL_WIDTH,
        };
        let entries = [Entry::new(EdgeChoice::Preset, "Preset"), Entry::new(EdgeChoice::Flat, "Flat"), Entry::new(EdgeChoice::Bevel, "Bevel")];
        self.field(
            ui,
            "Edge",
            None,
            {
                let wanted = shape_key(app, ShapeField::Edge);
                move |key| *key == wanted
            },
            |ui| {
                Stack::new().fill_width().gap(Gap::Tight).show(ui, |ui, _| {
                    let chosen = Segmented::new("Edge", Bind::given(choice), &entries).show(ui);
                    out.extend(session_edits(&chosen.events, "Edge", |choice| {
                        Some(shape_edit(
                            app,
                            ShapeValue::Edge(match choice {
                                EdgeChoice::Preset => None,
                                EdgeChoice::Flat => Some(EdgeSeed::Flat),
                                EdgeChoice::Bevel => Some(EdgeSeed::Bevel { width: start }),
                            }),
                        ))
                    }));
                    if let Some(EdgeSeed::Bevel { width }) = edge {
                        let typed = number(ui, "Bevel width", width);
                        out.extend(session_edits(&typed, "Bevel width", |v: &Option<f64>| {
                            Some(shape_edit(app, ShapeValue::Edge(Some(EdgeSeed::Bevel { width: (*v)? as f32 }))))
                        }));
                    }
                });
            },
        );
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

/// The edit of a shape field of the theme or of an app's own shape.
fn shape_edit(app: Option<&AppId>, value: ShapeValue) -> Edit {
    match app {
        None => Edit::SetShape(value),
        Some(id) => Edit::SetAppShape { app: id.clone(), value },
    }
}

/// A number field labelled `label` showing `value`; its edits.
fn number(ui: &mut Ui, label: &str, value: f32) -> craft_behavior::EditEvents<Option<f64>> {
    NumberField::new(label.to_owned(), Bind::given(Some(f64::from(value)))).show(ui).edit.events
}

/// A field of a radius set: its label, read and write.
type RadiusPart = (&'static str, fn(&RadiusSet) -> f32, fn(&mut RadiusSet, f32));

/// The radii a theme's radius set holds, in a theme file's order; `sm` follows `control`.
const RADII: [RadiusPart; 6] = [
    ("Control", |r| r.control, |r, v| r.control = v),
    ("Surface", |r| r.surface, |r, v| r.surface = v),
    ("Window", |r| r.window, |r, v| r.window = v),
    ("Panel", |r| r.panel, |r, v| r.panel = v),
    ("Button", |r| r.button, |r, v| r.button = v),
    ("Pill", |r| r.pill, |r, v| r.pill = v),
];

/// A field of a radius offset: its label, read and write.
type OffsetPart = (&'static str, fn(&RadiusOffset) -> f32, fn(&mut RadiusOffset, f32));

/// The tiers a radius offset moves.
const OFFSETS: [OffsetPart; 4] = [
    ("Control", |o| o.control.unwrap_or(0.0), |o, v| o.control = Some(v)),
    ("Surface", |o| o.surface.unwrap_or(0.0), |o, v| o.surface = Some(v)),
    ("Window", |o| o.window.unwrap_or(0.0), |o, v| o.window = Some(v)),
    ("Panel", |o| o.panel.unwrap_or(0.0), |o, v| o.panel = Some(v)),
];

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
