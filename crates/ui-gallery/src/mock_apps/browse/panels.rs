//! The side columns: the library's folders on the left, the histogram and Quick Develop on the right.

use super::histogram;
use craft_behavior::{Selection, keyed};
use craft_ui::buttons::Button;
use craft_ui::choice::Checkbox;
use craft_ui::contract::SelectMode;
use craft_ui::contract::{Props as _, Scroll, Show as _, ShowCollection as _, ShowContainer as _, Tracked, bind_tracked};
use craft_ui::display::Text;
use craft_ui::form::{Field, SliderField};
use craft_ui::layout_components::{Row, Stack};
use craft_ui::list::{List, ListRow};
use craft_ui::sections::Section;
use egui::Ui;

/// The groups of the left column, each with its rows.
const GROUPS: [(&str, [&str; 3]); 3] = [
    ("Catalog", ["All Photographs", "Quick Collection", "Previous Import"]),
    ("Folders", ["Images", "Travel", "Archive"]),
    ("Collections", ["Advanced Features", "Radial Gradient", "Smart Collections"]),
];

/// The row picked in each group of the left column.
#[derive(Clone, Debug, PartialEq, craft_ui::contract::PlainData)]
pub(super) struct Places {
    catalog: Selection<usize>,
    folders: Selection<usize>,
    collections: Selection<usize>,
}

impl Default for Places {
    fn default() -> Self {
        let first = || Selection::new(vec![0], Some(0), Some(0));
        Places { catalog: first(), folders: first(), collections: Selection::default() }
    }
}

/// Catalog, Folders and Collections, with Import and Export at the foot.
pub(super) fn places(places: &mut &mut Tracked<Places>, ui: &mut Ui) {
    let (catalog, folders, collections) = bind_tracked!(places => catalog, folders, collections);
    let mut binds = [Some(catalog), Some(folders), Some(collections)];
    Stack::new()
        .fill()
        .footer(|ui, _| {
            Row::new().fill_width().show(ui, |ui, _| {
                Button::new("Import\u{2026}").show(ui);
                Button::new("Export\u{2026}").show(ui);
            });
        })
        .show(ui, |ui, _| {
            for ((title, rows), bind) in GROUPS.iter().zip(binds.iter_mut()) {
                let Some(mut bind) = bind.take() else { continue };
                Section::new(*title).initially_open(true).show(ui, |ui, _| {
                    let keys = [0usize, 1, 2];
                    List::<usize>::new(*title).select(SelectMode::Single).selection(bind.reborrowed()).show_items(
                        ui,
                        &keyed(&keys, |key: &usize| *key),
                        &mut |at, _| ListRow::new(rows[*at]),
                    );
                });
            }
        });
}

/// The Quick Develop sliders, in their order, with their ranges.
const SLIDERS: [(&str, f64, f64); 5] =
    [("Exposure", -5.0, 5.0), ("Contrast", -100.0, 100.0), ("Highlights", -100.0, 100.0), ("Shadows", -100.0, 100.0), ("Clarity", -100.0, 100.0)];

/// The right column's values.
#[derive(Clone, Debug, Default, PartialEq, craft_ui::contract::PlainData)]
pub(super) struct Develop {
    exposure: f64,
    contrast: f64,
    highlights: f64,
    shadows: f64,
    clarity: f64,
    original: bool,
}

/// The right column: Histogram, Quick Develop, Keywording and Metadata, with Sync buttons at the foot.
pub(super) fn develop(develop: &mut &mut Tracked<Develop>, ui: &mut Ui) {
    let (exposure, contrast, highlights, shadows, clarity, mut original) =
        bind_tracked!(develop => exposure, contrast, highlights, shadows, clarity, original);
    let mut sliders = [Some(exposure), Some(contrast), Some(highlights), Some(shadows), Some(clarity)];
    Stack::new()
        .fill()
        .scroll(Scroll::vertical())
        .footer(|ui, _| {
            Row::new().fill_width().show(ui, |ui, _| {
                Button::new("Sync").show(ui);
                Button::new("Reset").show(ui);
            });
        })
        .show(ui, |ui, _| {
            Section::new("Histogram").initially_open(true).show(ui, |ui, _| {
                histogram::draw(ui);
                Checkbox::new(original.reborrowed()).label("Original Photo").show(ui);
            });
            Section::new("Quick Develop").initially_open(true).show(ui, |ui, _| {
                for ((name, low, high), bind) in SLIDERS.iter().zip(sliders.iter_mut()) {
                    if let Some(bind) = bind.as_mut() {
                        SliderField::new(*name, bind.reborrowed(), *low..=*high).show(ui);
                    }
                }
            });
            Section::new("Keywording").initially_open(false).show(ui, |ui, _| {
                Text::new("Landscape, tulips, spring").show(ui);
            });
            Section::new("Metadata").initially_open(true).show(ui, |ui, _| {
                for (name, value) in [("File Name", "IMG_0007.dng"), ("Capture Time", "2026-04-18 09:41"), ("Camera", "LightCraft M1")] {
                    Field::new(name).show(ui, |ui, _| {
                        Text::new(value).show(ui);
                    });
                }
            });
        });
}
