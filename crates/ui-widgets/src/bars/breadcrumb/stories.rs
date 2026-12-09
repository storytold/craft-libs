//! Stories of `BreadcrumbBar`.

use super::BreadcrumbBar;
use crate::contract::{Entry, Show as _};
use crate::testing::{Drive, Fixture, StoryData, StoryOutput, story};
use egui::{Key, Modifiers, Ui};

fn crumbs() -> Vec<Entry<u8>> {
    ["photos", "2026", "trip", "day-one", "selects"].into_iter().zip(0u8..).map(|(name, at)| Entry::new(at, name)).collect()
}

#[story(BreadcrumbBar<'static, u8>, covers = [Default], drive = Drive::Never)]
fn breadcrumb_bar(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    BreadcrumbBar::new("Path", &crumbs()).show(ui).into()
}

/// A width the five crumbs do not fit in.
const NARROW: f32 = 160.0;

fn open_hidden(fixture: &mut Fixture) {
    fixture.key(Key::Tab, Modifiers::NONE);
    fixture.key(Key::ArrowDown, Modifiers::ALT);
}

#[story(BreadcrumbBar<'static, u8>, covers = [Open], drive = Drive::Custom(open_hidden))]
fn breadcrumb_bar_hidden_crumbs(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    ui.set_max_width(NARROW);
    crate::testing::memory::scoped(ui, |ui| BreadcrumbBar::new("Path", &crumbs()).show(ui)).into()
}

<<<<<<< HEAD
/// The three levels of the level-menu story, the root first.
fn level_crumbs() -> Vec<Entry<u8>> {
    ["photos", "2026", "trip"].into_iter().zip(0u8..).map(|(name, at)| Entry::new(at, name)).collect()
}

/// Each level's menu: the folders beside the next crumb, the one the path goes through checked, and after the last
/// crumb the trailing menu of the folders inside it.
fn level_menus() -> Vec<Vec<Entry<u8>>> {
    vec![
        vec![Entry::new(10, "2025"), Entry::new(1, "2026").checked(true)],
        vec![Entry::new(20, "home"), Entry::new(2, "trip").checked(true), Entry::new(21, "work")],
        vec![Entry::new(30, "day-one"), Entry::new(31, "day-two")],
    ]
}

/// Opens the first level's menu: Tab reaches its button, the first stop of the bar, and Alt+Down opens it.
fn open_level(fixture: &mut Fixture) {
    fixture.key(Key::Tab, Modifiers::NONE);
    fixture.key(Key::ArrowDown, Modifiers::ALT);
}

/// A path of three levels whose chevrons, and one after the last crumb, open each level's folders, as a file shelf's
/// header browses: the crumbs are labels and a picked folder shows in the readout.
#[story(BreadcrumbBar<'static, u8>, covers = [], drive = Drive::Custom(open_level), title = "Level menus")]
fn breadcrumb_bar_level_menus(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let (crumbs, menus) = (level_crumbs(), level_menus());
    let shown = crate::testing::memory::scoped(ui, |ui| BreadcrumbBar::with_menus("Path", &crumbs, &menus).show(ui));
    let (picked, _) = data.value_at("picked", None::<u8>);
    if shown.picked.is_some() {
        *picked = shown.picked;
    }
    let readout = format!("Picked: {}", (*picked).map_or_else(|| "nothing".to_owned(), |value| value.to_string()));
    StoryOutput::from(shown).readout(readout)
=======
/// FilmCraft's path (`BreadcrumbLook::Plain`): the current crumb in the ancestors' plain text, the crumbs joined by `/`.
#[story(BreadcrumbBar<'static, u8>, covers = [], drive = Drive::Never, title = "Plain")]
fn plain_breadcrumb_bar(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    crate::runtime::env::with_env(
        ui,
        |overrides| {
            overrides.values.set(super::BreadcrumbLook::Plain);
        },
        |ui| BreadcrumbBar::new("Path", &crumbs()).show(ui).into(),
    )
>>>>>>> 4d3914f57033140a345d0ff3d1090d32961e02fb
}
