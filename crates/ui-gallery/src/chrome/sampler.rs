//! The Components scene and the States scene: a few representative controls, chosen so that the roles and shape fields
//! of a theme show somewhere, once as a sampler and once in every state side by side. The full stories stay in the
//! Components workspace.

use craft_behavior::ColumnWidth;
use craft_theme::variant::Tone;
use craft_theme::{Emphasis, Srgba, TypeRole, Variant};
use craft_ui::buttons::{Button, FILLED, Link, ToggleButton};
use craft_ui::choice::{Checkbox, Radio, RadioGroup, Segmented, Swatch, Switch};
use craft_ui::contract::{Bind, Entry, Gap, MemoView, Pad, Props as _, Remember as _, Scroll, Show as _, ShowContainer as _};
use craft_ui::display::{Badge, Kbd, Progress, Shade, Text};
use craft_ui::form::SliderField;
use craft_ui::layout_components::{Grid, Row, Stack};
use craft_ui::list::ListRow;
use craft_ui::notices::{Notice, NoticeLayout};
use craft_ui::pickers::{Select, SelectLook};
use craft_ui::primitives::Span;
use craft_ui::runtime::env::{Env, Forced, forced_state};
use craft_ui::shell::{Caption, CaptionButton, CaptionFamily};
use craft_ui::style::{Ink, SurfaceKind};
use craft_ui::text::{NumberField, RunWord, TextField, WordRange, WordRun, WordState};
use egui::Ui;

/// The values the specimens edit.
#[derive(Clone, Debug, PartialEq)]
struct Samples {
    on: bool,
    choice: u8,
    number: Option<f64>,
    text: String,
    level: f64,
    word: Option<WordRange<usize>>,
    #[cfg(feature = "color-ui")]
    well: craft_color_ui::ui::Well,
}

impl Default for Samples {
    fn default() -> Self {
        Samples::new(false)
    }
}

impl Samples {
    /// Fresh values; `selected` sets every value that has an on state to on.
    fn new(selected: bool) -> Self {
        Samples {
            on: selected,
            choice: u8::from(selected),
            number: Some(12.0),
            text: "Layer 1".to_owned(),
            level: if selected { 70.0 } else { 30.0 },
            word: selected.then(|| WordRange::one(0)),
            #[cfg(feature = "color-ui")]
            well: craft_color_ui::ui::Well::Primary,
        }
    }
}

/// One control of the sampler: its row label and how it shows with the values and `enabled`.
struct Specimen {
    name: &'static str,
    show: fn(&mut Ui, &mut Samples, bool),
}

/// The cards stand in one column, as the gallery's cards do in a grid.
const ONE_COLUMN: [ColumnWidth; 1] = [ColumnWidth::fill(1.0)];

const CHOICES: [(u8, &str); 3] = [(0, "Left"), (1, "Centre"), (2, "Right")];

fn choices() -> Vec<Entry<u8>> {
    CHOICES.iter().map(|(value, label)| Entry::new(*value, *label)).collect()
}

const SPECIMENS: [Specimen; 15] = [
    Specimen { name: "Primary", show: |ui, _, enabled| drop(Button::new("Apply").variant(Variant::PRIMARY).enabled(enabled).show(ui)) },
    Specimen { name: "Secondary", show: |ui, _, enabled| drop(Button::new("Cancel").enabled(enabled).show(ui)) },
    Specimen { name: "Ghost", show: |ui, _, enabled| drop(Button::new("More").variant(Variant::GHOST).enabled(enabled).show(ui)) },
    Specimen { name: "Danger", show: |ui, _, enabled| drop(Button::new("Delete").variant(Variant::DANGER).enabled(enabled).show(ui)) },
    Specimen { name: "Toggle", show: |ui, s, enabled| drop(ToggleButton::new("Bold", Bind::bound(&mut s.on)).enabled(enabled).show(ui)) },
    Specimen { name: "Checkbox", show: |ui, s, enabled| drop(Checkbox::new(Bind::bound(&mut s.on)).label("Snap to grid").enabled(enabled).show(ui)) },
    Specimen { name: "Switch", show: |ui, s, enabled| drop(Switch::new(Bind::bound(&mut s.on)).label("Show rulers").enabled(enabled).show(ui)) },
    Specimen {
        name: "Radio",
        show: |ui, s, enabled| {
            let _ = RadioGroup::new("Align", Bind::bound(&mut s.choice)).show(ui, |ui, _| {
                Stack::new().show(ui, |ui, _| {
                    for (value, label) in CHOICES {
                        Radio::new(value).label(label).enabled(enabled).show(ui);
                    }
                });
            });
        },
    },
    Specimen {
        name: "Segmented",
        show: |ui, s, enabled| drop(Segmented::new("Align", Bind::bound(&mut s.choice), &choices()).enabled(enabled).show(ui)),
    },
    Specimen { name: "Select", show: |ui, s, enabled| drop(Select::new("Align", Bind::bound(&mut s.choice), &choices()).enabled(enabled).show(ui)) },
    Specimen { name: "Number", show: |ui, s, enabled| drop(NumberField::new("Size", Bind::bound(&mut s.number)).enabled(enabled).show(ui)) },
    Specimen {
        name: "Slider",
        show: |ui, s, enabled| drop(SliderField::new("Opacity", Bind::bound(&mut s.level), 0.0..=100.0).enabled(enabled).show(ui)),
    },
    Specimen { name: "Text", show: |ui, s, enabled| drop(TextField::new("Name", Bind::bound(&mut s.text)).enabled(enabled).show(ui)) },
    Specimen {
        name: "Colour wells",
        show: |ui, s, _| {
            #[cfg(feature = "color-ui")]
            colour_wells(ui, &mut s.well);
            #[cfg(not(feature = "color-ui"))]
            let _ = (ui, s);
        },
    },
    Specimen {
        name: "Caption",
        show: |ui, _, enabled| {
            Row::new().show(ui, |ui, _| {
                for (caption, family) in CAPTIONS {
                    CaptionButton::new(caption, family).enabled(enabled).show(ui);
                }
            });
        },
    },
];

/// The sampler's colour wells: a pair whose active well is `active`, so `shape.wells` shows.
#[cfg(feature = "color-ui")]
pub fn colour_wells(ui: &mut Ui, active: &mut craft_color_ui::ui::Well) {
    use craft_color_ui::ui::{PairWell, SwatchPair};
    use craft_theme::Srgba;
    let wells = [PairWell::new("Foreground colour", Srgba::rgb(0.1, 0.3, 0.8)), PairWell::new("Background colour", Srgba::WHITE)];
    let _ = SwatchPair::<()>::new("Colours", wells, Bind::bound(active)).popover(false).show(ui);
}

/// The caption buttons whose faces take the caption roles: the Windows close button's red, the Adwaita disc and the
/// Breeze pressed fill.
const CAPTIONS: [(Caption, CaptionFamily); 3] =
    [(Caption::Close, CaptionFamily::Windows), (Caption::Minimize, CaptionFamily::Adwaita), (Caption::Minimize, CaptionFamily::Breeze)];

/// The words of the sampler's word run.
fn words() -> Vec<RunWord<usize>> {
    ["Recognised", "text"].into_iter().enumerate().map(|(key, text)| RunWord { key, text: text.to_owned(), state: WordState::Normal }).collect()
}

/// One specimen card of the sampler: the component's name over its controls, in the frame the gallery's cards have.
fn card(ui: &mut Ui, title: &str, mut body: impl FnMut(&mut Ui)) {
    let _ = super::card::frame(title, Pad::Regular).id(ui.scope_id().with(("sampler card", title))).show(ui, |ui, _| {
        Stack::new().fill_width().show(ui, |ui, _| body(ui));
    });
}

/// The sampler's specimen `name` from the table, on its own card.
fn specimen_card(ui: &mut Ui, samples: &mut Samples, name: &str) {
    let specimen = SPECIMENS.iter().find(|specimen| specimen.name == name).expect("a listed specimen");
    card(ui, name, |ui| (specimen.show)(ui, samples, true));
}

/// The width of a surface band's label column: wide enough for the longest role code in the mono face.
const BAND_LABEL_WIDTH: ColumnWidth = ColumnWidth::Controls(5.5);

/// The columns of a surface band: the kind with its role's colour over the role code, then the buttons. Every band uses
/// them, so the buttons line up down the card.
const BAND_COLUMNS: [ColumnWidth; 2] = [BAND_LABEL_WIDTH, ColumnWidth::fill(1.0)];

/// The Surfaces card: one band per surface kind that reads a fill of its own, across the card's width, labelled with
/// the kind, the role it fills with and that role's colour, then the buttons on it. Kinds that fill with the same role
/// follow one another.
fn surfaces(ui: &mut Ui) {
    let tokens = Env::of(ui).tokens.clone();
    let mut samples = Samples::default();
    // A knob rides on a track, a scrim and a frame draw no text-bearing fill.
    let mut kinds: Vec<SurfaceKind> =
        SurfaceKind::ALL.into_iter().filter(|kind| !matches!(kind, SurfaceKind::Knob | SurfaceKind::Scrim | SurfaceKind::Frame)).collect();
    kinds.sort_by_key(|kind| SurfaceKind::ALL.iter().position(|other| other.fill_token() == kind.fill_token()));
    card(ui, "Surfaces", |ui| {
        for &surface in &kinds {
            Stack::new().surface(surface).fill_width().pad(Pad::Control).show(ui, |ui, _| {
                Grid::new(&BAND_COLUMNS).gap(Gap::Item).fill_width().show(ui, |ui, _| {
                    // The code reads muted on a panel; on a strong fill the surface's own ink is the one that reads.
                    let code_shade = if surface.ink() == Ink::OnDark { Shade::Normal } else { Shade::Muted };
                    let token = surface.fill_token();
                    Stack::new().show(ui, |ui, _| {
                        Row::new().show(ui, |ui, _| {
                            Text::new(format!("{surface:?}")).show(ui);
                            if let Some(token) = token {
                                Swatch::new(token.path(), Srgba::from(tokens.color.get(token))).show(ui);
                            }
                        });
                        if let Some(token) = token {
                            Text::new(token.path()).shade(code_shade).role(TypeRole::Mono).show(ui);
                        }
                    });
                    Row::new().show(ui, |ui, _| {
                        for specimen in &SPECIMENS[..3] {
                            (specimen.show)(ui, &mut samples, true);
                        }
                    });
                });
            });
        }
    });
}

/// The sampler, in a memoized view that runs again only when its scope changes: the surfaces, then each control, notice
/// and display component on a card of its own.
pub fn show_components(ui: &mut Ui) {
    let _ = MemoView::new("craft-ui-gallery.sampler", (), |_: &mut (), ui: &mut Ui| {
        Stack::new().fill().scroll(Scroll::vertical()).show(ui, |ui, cx| {
            let samples = cx.keep::<Samples>();
            Grid::new(&ONE_COLUMN).gap(Gap::Item).fill_width().show(ui, |ui, _| {
                surfaces(ui);
                card(ui, "Button", |ui| {
                    Row::new().show(ui, |ui, _| {
                        for specimen in &SPECIMENS[..4] {
                            (specimen.show)(ui, samples, true);
                        }
                    });
                });
                for specimen in &SPECIMENS[4..] {
                    specimen_card(ui, samples, specimen.name);
                }
                card(ui, "Notice", |ui| {
                    for tone in [Tone::Info, Tone::Good, Tone::Warn, Tone::Bad] {
                        Notice::new(tone, "Saved to the library").show(ui);
                    }
                    Notice::new(Tone::Neutral, "Copied").layout(NoticeLayout::Toast).show(ui);
                });
                card(ui, "Badge", |ui| {
                    Row::new().show(ui, |ui, _| {
                        Badge::new("New").show(ui);
                        Kbd::new("Cmd+S").show(ui);
                        Text::new("Muted").shade(Shade::Muted).show(ui);
                    });
                    // The status roles: a soft badge takes a tone's fill and edge, a solid one its solid fills.
                    for emphasis in [Emphasis::Soft, Emphasis::Solid] {
                        Row::new().show(ui, |ui, _| {
                            for tone in [Tone::Info, Tone::Good, Tone::Warn, Tone::Bad] {
                                Badge::new("Status").variant(Variant::look(emphasis, tone)).show(ui);
                            }
                        });
                    }
                });
                card(ui, "Progress", |ui| {
                    Progress::new(0.4).show(ui);
                });
                card(ui, "Filled button", |ui| {
                    Button::new("Fill").variant(FILLED).show(ui);
                });
                card(ui, "Filled select", |ui| {
                    Select::new("Blend", Bind::bound(&mut samples.choice), &choices()).look(SelectLook::Filled).show(ui);
                });
                card(ui, "Link", |ui| {
                    Link::new("Learn more").show(ui);
                });
                card(ui, "Swatch", |ui| {
                    Swatch::new("Glass", Srgba::new(0.2, 0.4, 0.8, 0.5)).show(ui);
                });
                card(ui, "List row", |ui| {
                    ListRow::new("Layer 1").striped(true).show(ui);
                    ListRow::new("Layer 2").show(ui);
                    ListRow::new("Search")
                        .lines(vec![Span::new("the light over the "), Span::new("harbour").highlight(), Span::new(" turned grey")])
                        .show(ui);
                });
                shared(ui);
                card(ui, "Word run", |ui| {
                    WordRun::new("Recognised text", &words(), Bind::bound(&mut samples.word)).show(ui);
                });
            });
        });
    })
    .show(ui);
}

/// One column of the States grid: its header, the state it forces, whether the values are on and whether the controls
/// are enabled. Selected and disabled are the controls' own props; the others are forced.
struct Column {
    name: &'static str,
    forced: Option<Forced>,
    selected: bool,
    enabled: bool,
}

const COLUMNS: [Column; 7] = [
    Column { name: "Rest", forced: None, selected: false, enabled: true },
    Column { name: "Hover", forced: Some(Forced::Hover), selected: false, enabled: true },
    Column { name: "Pressed", forced: Some(Forced::Pressed), selected: false, enabled: true },
    Column { name: "Selected", forced: None, selected: true, enabled: true },
    Column { name: "Focused", forced: Some(Forced::Focused), selected: false, enabled: true },
    Column { name: "Disabled", forced: None, selected: false, enabled: false },
    Column { name: "Inactive", forced: Some(Forced::WindowInactive), selected: true, enabled: true },
];

const GRID: [ColumnWidth; 8] = [ColumnWidth::fill(1.0); 8];

/// The States grid: the sampler's controls in every state, one row per control.
pub fn show_states(ui: &mut Ui) {
    let _ = MemoView::new("craft-ui-gallery.states", (), |_: &mut (), ui: &mut Ui| {
        Stack::new().fill().scroll(Scroll::vertical()).show(ui, |ui, _| {
            Grid::new(&GRID).fill_width().show(ui, |ui, _| {
                Text::new("").show(ui);
                for column in &COLUMNS {
                    Text::new(column.name).shade(Shade::Muted).show(ui);
                }
                for specimen in &SPECIMENS {
                    Text::new(specimen.name).shade(Shade::Muted).show(ui);
                    for column in &COLUMNS {
                        Stack::new().show(ui, |ui, _| {
                            let mut samples = Samples::new(column.selected);
                            match column.forced {
                                Some(forced) => forced_state(ui, forced, |ui| (specimen.show)(ui, &mut samples, column.enabled)),
                                None => (specimen.show)(ui, &mut samples, column.enabled),
                            }
                        });
                    }
                }
            });
        });
    })
    .show(ui);
}

/// The domain components that draw roles no basic control names: the dock grip marks, the canvas overlays and the
/// histogram plot.
fn shared(ui: &mut Ui) {
    use craft_ui::docking::{DragUnit, GroupGrip, PanelKey};
    card(ui, "Dock grip", |ui| drop(GroupGrip::new(DragUnit::Group(0usize), PanelKey::of(&0usize)).label("Move tab group").show(ui)));
    card(ui, "Canvas", canvas);
    #[cfg(feature = "imaging")]
    card(ui, "Histogram", histogram);
}

/// The sampler canvas's size: the document it shows is this many points across at 100 %.
const CANVAS_STAGE: egui::Vec2 = egui::vec2(320.0, 120.0);

/// A small canvas with a static selection marquee (marching ants repaint without end), guides and a grid over an empty document.
fn canvas(ui: &mut Ui) {
    use craft_behavior::kurbo::{Point, Rect as DocRect};
    use craft_behavior::{Axis, CanvasView};
    use craft_ui::canvas::{Canvas, Guide, GuideKey};
    use craft_ui::canvas_controls::{CanvasGrid, Guides, Marquee, MarqueeLook, StraightLinePreview};
    let size = CANVAS_STAGE;
    // design: allow[contract/allocate](a fixed stage the canvas controls are laid over by rect; the canvas takes the room it is given)
    let (room, _) = ui.allocate_exact_size(size, egui::Sense::hover());
    let id = ui.scope_id().with("sampler canvas");
    let view = CanvasView::new(room, Point::new(160.0, 60.0), 1.0 / f64::from(ui.pixels_per_point()));
    let bounds = DocRect::new(0.0, 0.0, f64::from(CANVAS_STAGE.x), f64::from(CANVAS_STAGE.y));
    let guides = vec![Guide::new(GuideKey::new(1), Axis::X, 40.0), Guide::new(GuideKey::new(2), Axis::Y, 30.0)];
    let _ = Canvas::new("Sample canvas").id(id).view(view).show_at(ui, room, |ui, body| {
        CanvasGrid::new("Grid").spacing((40.0, 40.0).into()).subdivisions(4).bounds(bounds).show_at(ui, body.rect);
        let _ = Guides::new("Guides", id, Bind::given(guides.clone())).selected_guides(&[GuideKey::new(2)]).show_at(ui, body.rect);
        Marquee::rect("Selection", DocRect::new(60.0, 20.0, 220.0, 100.0)).look(MarqueeLook::Band).show_at(ui, body.rect);
        StraightLinePreview::new("Straight line", Point::new(80.0, 90.0), Point::new(200.0, 40.0)).show_at(ui, body.rect)
    });
}

/// The histogram of the imaging crate, every channel colour.
#[cfg(feature = "imaging")]
fn histogram(ui: &mut Ui) {
    use craft_imaging::ui::{ChannelColor, Histogram, HistogramData};
    let bell =
        |centre: f32, width: f32| -> Vec<u32> { (0..256).map(|i| (9000.0 * (-((i as f32 - centre) / width).powi(2) / 2.0).exp()) as u32).collect() };
    let channels: Vec<Vec<u32>> = (0..7).map(|at| bell(60.0 + 20.0 * at as f32, 30.0)).collect();
    let colors = [
        ChannelColor::Neutral,
        ChannelColor::Red,
        ChannelColor::Green,
        ChannelColor::Blue,
        ChannelColor::Cyan,
        ChannelColor::Magenta,
        ChannelColor::Yellow,
    ];
    let pairs: Vec<(&[u32], ChannelColor)> = channels.iter().zip(colors).map(|(bins, color)| (bins.as_slice(), color)).collect();
    let data = HistogramData::channels(&pairs);
    let _ = Histogram::new("Histogram", &data).value("All channels").show(ui);
}
