//! Stories of the Blur Gallery's blur paths and the panel of the selected path.

use craft_ui::canvas::RasterSource as _;
use craft_ui::contract::{Show as _, Validity};
use craft_ui::runtime::env::Message;
use craft_ui::testing::{Drive, Grip, StoryData, StoryOutput, story};
use egui::{Ui, vec2};

use super::overlay::{POINT, slot};
use super::{BlurPath, BlurPaths, BlurPathsOverlay, BlurPathsPanel};
use crate::ui::mock_image::{MockImage, StoryView, story_canvas};

/// The most paths the invalid story accepts.
const MOST_PATHS: usize = 1;

/// The paths' state is the story's value under this name.
const PATHS: &str = "paths";

fn bounds(image: &MockImage) -> [f64; 4] {
    let size = image.size();
    [0.0, 0.0, f64::from(size.width), f64::from(size.height)]
}

/// A bent path, selected, and a straight one with a taper.
fn two_paths(bounds: [f64; 4]) -> BlurPaths {
    let mut paths = BlurPaths::new(bounds, BlurPath::new(vec![[0.15, 0.6], [0.4, 0.3], [0.7, 0.45]], 80.0, 0.0));
    paths.paths.push(BlurPath::new(vec![[0.3, 0.8], [0.85, 0.75]], 30.0, 40.0));
    paths.point = Some(1);
    paths.clean();
    paths
}

/// The picture with the paths over it.
fn on_picture(ui: &mut Ui, data: &mut StoryData, build: impl FnOnce(&MockImage) -> BlurPaths) -> StoryOutput {
    let image = MockImage::default();
    let (paths, paths_at) = data.value_at(PATHS, build(&image));
    story_canvas(ui, Some(&image), StoryView::Fit, |ui, at| {
        StoryOutput::from(BlurPathsOverlay::new("Blur paths", paths_at.bind(&mut *paths)).show_at(ui, at))
    })
}

#[story(BlurPathsOverlay<'static>, covers = [Default], drive = Drive::Drag(Grip::part(POINT.at(slot(0, 1))).toward(vec2(1.0, 0.0))))]
fn bent_and_straight(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    on_picture(ui, data, |image| two_paths(bounds(image)))
}

#[story(BlurPathsOverlay<'static>, covers = [Invalid], drive = Drive::Never)]
fn too_many_paths(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let image = MockImage::default();
    let (paths, paths_at) = data.value_at(PATHS, two_paths(bounds(&image)));
    let few =
        |paths: &BlurPaths| if paths.paths.len() > MOST_PATHS { Validity::Refuse(Message::new("There are too many paths")) } else { Validity::Ok };
    story_canvas(ui, Some(&image), StoryView::Fit, |ui, at| {
        StoryOutput::from(BlurPathsOverlay::new("Blur paths", paths_at.bind(&mut *paths).check(few)).show_at(ui, at))
    })
}

#[story(BlurPathsOverlay<'static>, covers = [Default], drive = Drive::Never)]
fn one_straight_path(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    on_picture(ui, data, |image| BlurPaths::new(bounds(image), BlurPath::straight()))
}

#[story(BlurPathsOverlay<'static>, covers = [Default], drive = Drive::Never)]
fn no_path(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    on_picture(ui, data, |image| BlurPaths::empty(bounds(image)))
}

fn panel(ui: &mut Ui, data: &mut StoryData, selected: Option<usize>) -> StoryOutput {
    let paths = data.value(PATHS, {
        let mut paths = two_paths([0.0, 0.0, 800.0, 600.0]);
        paths.selected = selected;
        paths
    });
    StoryOutput::from(BlurPathsPanel::new(paths).show(ui).response)
}

#[story(BlurPathsPanel<'static>, covers = [Default], drive = Drive::Never)]
fn panel_with_a_selected_path(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    panel(ui, data, Some(0))
}

#[story(BlurPathsPanel<'static>, covers = [Default], drive = Drive::Never)]
fn panel_without_a_selected_path(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    panel(ui, data, None)
}
