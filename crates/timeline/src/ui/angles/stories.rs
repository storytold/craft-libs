//! Multi-camera grid stories.

use super::{AngleCell, AngleGrid};
use craft_ui::contract::ShowContainer as _;
use craft_ui::layout_components::Stack;
use craft_ui::primitives::TextureCache;
use craft_ui::testing::pictures::{TEST_CARD_SIZE, test_card};
use craft_ui::testing::{Drive, StoryData, StoryOutput, stage_fitting, story};
use egui::{Ui, vec2};

fn cells() -> Vec<AngleCell> {
    ["1  Wide", "2  Close", "3  Left", "4  Right"].into_iter().map(AngleCell::new).collect()
}

fn picture(ui: &Ui) -> (egui::TextureId, egui::Vec2) {
    let [w, h] = TEST_CARD_SIZE;
    (TextureCache::texture(ui.ctx(), "timeline-angle-card", test_card), vec2(w as f32, h as f32))
}

#[story(AngleGrid<'static>, covers = [Default], drive = Drive::Never)]
fn angle_grid_two_by_two(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    let cells = cells();
    let card = picture(ui);
    let stage = stage_fitting(ui, |width| width * 9.0 / 16.0);
    Stack::new()
        .fill()
        .show_at(ui, stage, |ui, _| AngleGrid::new("Angles", &cells, 2, 2).picture(card).active(0).show(ui))
        .inner
        .map(Into::into)
        .unwrap_or_default()
}

#[story(AngleGrid<'static>, covers = [], drive = Drive::Never)]
fn angle_grid_paged(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    let cells = cells();
    let card = picture(ui);
    let stage = stage_fitting(ui, |width| width * 9.0 / 16.0);
    Stack::new()
        .fill()
        .show_at(ui, stage, |ui, _| AngleGrid::new("Angles", &cells, 2, 2).picture(card).pager((1, 3)).show(ui))
        .inner
        .map(Into::into)
        .unwrap_or_default()
}

#[story(AngleGrid<'static>, covers = [])]
fn angle_grid_recording(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let cells = cells();
    let card = picture(ui);
    let stage = stage_fitting(ui, |width| width * 9.0 / 16.0);
    Stack::new()
        .fill()
        .show_at(ui, stage, |ui, _| {
            AngleGrid::new("Angles", &cells, 2, 2).picture(card).active(0).recording(true).record(data.bind("armed", true)).show(ui)
        })
        .inner
        .map(Into::into)
        .unwrap_or_default()
}

#[story(AngleGrid<'static>, covers = [Empty], drive = Drive::Never)]
fn angle_grid_empty(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    let card = picture(ui);
    let stage = stage_fitting(ui, |width| width * 9.0 / 16.0);
    Stack::new()
        .fill()
        .show_at(ui, stage, |ui, _| AngleGrid::new("Angles", &[], 2, 2).picture(card).show(ui))
        .inner
        .map(Into::into)
        .unwrap_or_default()
}
