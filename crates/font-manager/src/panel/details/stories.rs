//! Stories of the details sheet and its style rows.

use craft_ui::contract::ShowCollection as _;
use craft_ui::runtime::env::Env;
use craft_ui::testing::{Drive, StoryData, StoryOutput, show_as_only_item, story};
use egui::{Id, Ui};

use super::rows::{Action, Lines, StyleKey, StyleLine, StyleList, StyleRow};
use super::{CancelFocus, DetailsSheet, DetailsWords};
use crate::panel::app::Detail;
use crate::panel::faces::Owner;
use crate::panel::fixtures::{SharedPanel, VARIABLE, story_catalog, story_panel};
use crate::panel::samples::PANGRAM;
use crate::panel::specimen::HeldFace;
use crate::panel::subsets::SubsetFont;

/// The sample size of the stories, in points.
const POINTS: f32 = 24.0;

/// A panel that shows the sheet of the first catalogue family, or of the first installed one.
fn panel_with(installed: bool) -> SharedPanel {
    let mut panel = story_panel();
    panel.detail =
        if installed { panel.installed.first().map(|family| Detail::Installed(family.name.clone(), family.source)) } else { Some(Detail::Family(1)) };
    SharedPanel::new(panel)
}

fn sheet(ui: &mut Ui, data: &mut StoryData, installed: bool) -> StoryOutput {
    let shared = data.value::<Option<SharedPanel>>("panel", None).get_or_insert_with(|| panel_with(installed)).clone();
    let mut panel = shared.lock();
    DetailsSheet::new(&mut panel).show(ui).into()
}

#[story(DetailsSheet<'static>, covers = [], drive = Drive::Never)]
fn family_sheet(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    sheet(ui, data, false)
}

#[story(DetailsSheet<'static>, covers = [], drive = Drive::Never)]
fn installed_sheet(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    sheet(ui, data, true)
}

fn lines(count: usize) -> Vec<StyleLine> {
    let catalog = story_catalog();
    let face = catalog.styles("Hack").into_iter().next();
    (0..count)
        .map(|n| {
            let action = if n % 2 == 0 { Action::Install(format!("ofl/hack/Style{n}.ttf")) } else { Action::None };
            StyleLine::new(
                StyleKey::Story(n),
                format!("Style {n}"),
                face.clone().map(|face| HeldFace::local(Owner::Installed, face, &catalog)),
                action,
            )
        })
        .collect()
}

fn list(ui: &mut Ui, count: usize) -> StoryOutput {
    list_of(ui, &lines(count), PANGRAM)
}

fn list_of(ui: &mut Ui, lines: &[StyleLine], sample: &str) -> StoryOutput {
    let words = Env::of(ui).words::<DetailsWords>();
    let source = Lines::new(lines);
    let cancels = CancelFocus::new(Id::NULL);
    StyleList::new("Styles", words.no_styles.clone())
        .show_items(ui, &source, &mut |key, _| StyleRow::new(source.row(key), "Hack", sample, POINTS, &words, &cancels))
        .into()
}

#[story(StyleList, covers = [Empty], drive = Drive::Never)]
fn style_list_empty(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    list(ui, 0)
}

#[story(StyleList, covers = [One], drive = Drive::Never)]
fn style_list_one(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    list(ui, 1)
}

#[story(StyleList, covers = [Default, Many], drive = Drive::Never)]
fn style_list_many(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    list(ui, 4)
}

/// The styles of one variable subset from the preview service.
#[story(StyleList, covers = [], drive = Drive::Never)]
fn style_list_variable(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    let face = HeldFace::Subset(SubsetFont { key: "story/orbitron".to_owned(), bytes: VARIABLE.into() });
    let styles = [(0, "Regular", 400.0), (1, "Bold", 700.0), (2, "Black", 900.0)];
    let lines =
        styles.map(|(n, name, weight)| StyleLine::new(StyleKey::Story(n), name, Some(face.clone()), Action::None).at(vec![(*b"wght", weight)]));
    list_of(ui, &lines, "Orbitron")
}

#[story(StyleRow<'static>, covers = [Default], drive = Drive::Never)]
fn style_row_installing(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    row(ui, &StyleLine::new(StyleKey::Story(0), "Bold", None, Action::Downloading(0, Some(0.4))))
}

/// An installed style in a host that applies fonts.
#[story(StyleRow<'static>, covers = [], drive = Drive::Never)]
fn style_row_apply(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    let catalog = story_catalog();
    let face = catalog.styles("Hack").into_iter().next();
    let action = face.clone().map_or(Action::None, |face| Action::Remove(Box::new(face)));
    let held = face.clone().map(|face| HeldFace::local(Owner::Installed, face, &catalog));
    row(ui, &StyleLine::new(StyleKey::Story(0), "Regular", held, action).applying(face))
}

fn row(ui: &mut Ui, line: &StyleLine) -> StoryOutput {
    let words = Env::of(ui).words::<DetailsWords>();
    let cancels = CancelFocus::new(Id::NULL);
    show_as_only_item(ui, StyleRow::new(line, "Hack", PANGRAM, POINTS, &words, &cancels)).into()
}
