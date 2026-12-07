//! The Components scene and the States scene: a few representative controls, chosen so that the roles and shape fields
//! of a theme show somewhere, once as a sampler and once in every state side by side. The full stories stay in the
//! Components workspace.

use craft_behavior::ColumnWidth;
use craft_theme::variant::Tone;
use craft_theme::{Emphasis, Srgba, Variant};
use craft_ui::buttons::{Button, FILLED, Link, ToggleButton};
use craft_ui::choice::{Checkbox, Radio, RadioGroup, Segmented, Swatch, Switch};
use craft_ui::contract::{Bind, Entry, MemoView, Props as _, Remember as _, Show as _, ShowContainer as _};
use craft_ui::display::{Badge, Divider, Kbd, Progress, Shade, Text};
use craft_ui::form::SliderField;
use craft_ui::layout_components::{Grid, Row, Stack};
use craft_ui::list::ListRow;
use craft_ui::notices::{Notice, NoticeLayout};
use craft_ui::pickers::{Select, SelectLook};
use craft_ui::runtime::env::{Forced, forced_state};
use craft_ui::shell::{Caption, CaptionButton, CaptionFamily};
use craft_ui::style::SurfaceKind;
use craft_ui::text::{NumberField, RunWord, TextField, WordRun, WordState};
use egui::Ui;

/// The values the specimens edit.
#[derive(Clone, Debug, PartialEq)]
struct Samples {
    on: bool,
    choice: u8,
    number: Option<f64>,
    text: String,
    level: f64,
    word: Option<usize>,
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
            word: selected.then_some(0),
        }
    }
}

/// One control of the sampler: its row label and how it shows with the values and `enabled`.
struct Specimen {
    name: &'static str,
    show: fn(&mut Ui, &mut Samples, bool),
}

const CHOICES: [(u8, &str); 3] = [(0, "Left"), (1, "Centre"), (2, "Right")];

fn choices() -> Vec<Entry<u8>> {
    CHOICES.iter().map(|(value, label)| Entry::new(*value, *label)).collect()
}

const SPECIMENS: [Specimen; 14] = [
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

/// The caption buttons whose faces take the caption roles: the Windows close button's red, the Adwaita disc and the
/// Breeze pressed fill.
const CAPTIONS: [(Caption, CaptionFamily); 3] =
    [(Caption::Close, CaptionFamily::Windows), (Caption::Minimize, CaptionFamily::Adwaita), (Caption::Minimize, CaptionFamily::Breeze)];

/// The words of the sampler's word run.
fn words() -> Vec<RunWord<usize>> {
    ["Recognised", "text"].into_iter().enumerate().map(|(key, text)| RunWord { key, text: text.to_owned(), state: WordState::Normal }).collect()
}

/// The sampler, in a memoized view that runs again only when its scope changes: a few controls on each surface, then
/// every control, a notice of each tone and the display components.
pub fn show_components(ui: &mut Ui) {
    let _ = MemoView::new("craft-ui-gallery.sampler", (), |_: &mut (), ui: &mut Ui| {
        Stack::new().show(ui, |ui, cx| {
            let samples = cx.keep::<Samples>();
            // Every surface kind, so each surface role shows.
            for surface in SurfaceKind::ALL {
                Stack::new().surface(surface).show(ui, |ui, _| {
                    Row::new().show(ui, |ui, _| {
                        for specimen in &SPECIMENS[..3] {
                            (specimen.show)(ui, samples, true);
                        }
                    });
                });
            }
            for specimen in &SPECIMENS {
                (specimen.show)(ui, samples, true);
            }
            Divider::horizontal().show(ui);
            for tone in [Tone::Info, Tone::Good, Tone::Warn, Tone::Bad] {
                Notice::new(tone, "Saved to the library").show(ui);
            }
            Notice::new(Tone::Neutral, "Copied").layout(NoticeLayout::Toast).show(ui);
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
            Progress::new(0.4).show(ui);
            Row::new().show(ui, |ui, _| {
                Button::new("Fill").variant(FILLED).show(ui);
                Select::new("Blend", Bind::bound(&mut samples.choice), &choices()).look(SelectLook::Filled).show(ui);
                Link::new("Learn more").show(ui);
                Swatch::new("Glass", Srgba::new(0.2, 0.4, 0.8, 0.5)).show(ui);
            });
            ListRow::new("Layer 1").striped(true).show(ui);
            ListRow::new("Layer 2").show(ui);
            WordRun::new("Recognised text", &words(), Bind::bound(&mut samples.word)).show(ui);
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
    })
    .show(ui);
}
