//! Stories of `AppIcon`.

use super::{AppIcon, AppIconSize};
use crate::contract::Show as _;
use crate::list::ThumbSize;
use crate::style::AppIconArt;
use crate::testing::{Drive, StoryData, StoryOutput, story};
use craft_host::AppIconSource;
use egui::Ui;
use std::sync::Arc;

/// A full-colour master: a rounded tile with a disc.
const MASTER: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 64 64"><rect x="2" y="2" width="60" height="60" rx="14" fill="#2f6fde"/><circle cx="32" cy="32" r="16" fill="#f4c542"/><circle cx="32" cy="32" r="7" fill="#2f6fde"/></svg>"##;
/// The 16-point drawing: the disc alone, solid, where the master's ring would blur.
const SMALL_16: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><rect width="16" height="16" rx="3" fill="#2f6fde"/><circle cx="8" cy="8" r="5" fill="#f4c542"/></svg>"##;
const ICON: AppIconSource = AppIconSource::new(MASTER).small(&[(16, SMALL_16)]);

/// An app's icon at the real sizes an OS shows it, its own 16-point drawing at 16 and the master elsewhere, then at
/// the token sizes a tile uses, then the placeholder of an app with no icon.
#[story(AppIcon, covers = [Default], drive = Drive::Never)]
fn app_icon(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    let art = AppIconArt::of_source(&ICON).map(Arc::new);
    ui.horizontal(|ui| {
        for side in [16, 24, 32, 48, 128] {
            AppIcon::of("Sample app", "story-app", art.clone()).extent(AppIconSize::Real(side)).show(ui);
        }
        AppIcon::of("Sample app", "story-app", art.clone()).extent(AppIconSize::Thumb(ThumbSize::Large)).show(ui);
        AppIcon::of("Sample app", "story-app", art.clone()).show(ui);
        AppIcon::of("Sample app", "story-app", None).extent(AppIconSize::Real(48)).show(ui)
    })
    .inner
    .into()
}
