//! Stories of the render queue list.

use super::{RenderItemId, RenderQueueItem, RenderQueueList, RenderQueueLook, RenderQueueStyle, RenderStatus};
use craft_behavior::Selection;
use craft_ui::contract::Bind;
use craft_ui::testing::{Drive, StoryData, StoryOutput, story};
use egui::Ui;
use std::time::Duration;

fn item(id: u64, status: RenderStatus) -> RenderQueueItem {
    RenderQueueItem::new(RenderItemId::new(id), "Sequence 01", format!("out{id}.mp4"), "Match Source", status)
}

fn queue(ui: &mut Ui, data: &mut StoryData, items: &[RenderQueueItem], running: bool) -> StoryOutput {
    let (selection, selection_at) = data.value_at("selection", Selection::<RenderItemId>::default());
    RenderQueueList::new("Destinations", items, selection_at.bind(selection)).running(running).show(ui).into()
}

#[story(RenderQueueList<'static>, covers = [Default, Many], drive = Drive::Never)]
fn render_queue(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let items = [
        item(1, RenderStatus::Ready),
        item(2, RenderStatus::encoding(0.42, Some(Duration::from_secs(75)))),
        item(3, RenderStatus::Done),
        item(4, RenderStatus::failed("Disk full", Some(0.2))),
        item(5, RenderStatus::cancelled(Some(0.35))),
    ];
    queue(ui, data, &items, true)
}

/// The stacked look (FilmCraft's): names wrap over their status, the buttons in a line under each item.
#[story(RenderQueueList<'static>, covers = [], drive = Drive::Never)]
fn render_queue_stacked(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let items = [
        item(1, RenderStatus::Ready),
        item(2, RenderStatus::encoding(0.42, Some(Duration::from_secs(75)))),
        item(3, RenderStatus::failed("Disk full", Some(0.2))),
    ];
    craft_ui::runtime::env::with_env(
        ui,
        |overrides| {
            overrides.values.set(RenderQueueLook::Stacked);
        },
        |ui| queue(ui, data, &items, true),
    )
}

#[story(RenderQueueList<'static>, covers = [Empty], drive = Drive::Never)]
fn render_queue_empty(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    queue(ui, data, &[], false)
}

fn jobs(ui: &mut Ui, data: &mut StoryData, items: &[RenderQueueItem]) -> StoryOutput {
    let ((selection, selection_at), (finished, finished_at)) = data.pair_at(("selection", Selection::<RenderItemId>::default()), ("finished", false));
    RenderQueueList::new("Jobs", items, selection_at.bind(selection))
        .style(RenderQueueStyle::Jobs)
        .show_finished(finished_at.bind(finished))
        .show(ui)
        .into()
}

#[story(RenderQueueList<'static>, drive = Drive::Never)]
fn render_queue_jobs(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    jobs(ui, data, &[item(1, RenderStatus::working(None, "Working"))])
}

#[story(RenderQueueList<'static>, drive = Drive::Never)]
fn render_queue_jobs_many(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    jobs(
        ui,
        data,
        &[
            item(1, RenderStatus::Ready),
            item(2, RenderStatus::working(Some(0.4), "Processing")),
            item(3, RenderStatus::encoding(0.6, None)),
            item(4, RenderStatus::Done),
            item(5, RenderStatus::failed("Disk full", Some(0.2))),
            item(6, RenderStatus::cancelled(Some(0.35))),
        ],
    )
}

/// The strip of background jobs and results: a running job with Cancel, a result that can be shown in the file
/// manager, one that cannot, and a failed job.
#[story(RenderQueueList<'static>, drive = Drive::Never)]
fn render_queue_strip(ui: &mut Ui, _data: &mut StoryData) -> StoryOutput {
    let items = strip_items();
    RenderQueueList::new("Jobs", &items, Bind::kept()).style(RenderQueueStyle::Strip).show(ui).into()
}

/// The strip over a body, laid out as a toast at the body's end-bottom corner.
#[story(RenderQueueList<'static>, drive = Drive::Never)]
fn render_queue_strip_corner(ui: &mut Ui, _data: &mut StoryData) -> StoryOutput {
    let items = strip_items();
    let body = ui.group(|ui| ui.allocate_space(egui::vec2(520.0, 320.0)).1).inner;
    RenderQueueList::new("Jobs", &items, Bind::kept()).style(RenderQueueStyle::Strip).corner(body).show(ui).into()
}

fn strip_items() -> [RenderQueueItem; 4] {
    [
        RenderQueueItem::new(RenderItemId::new(1), "Clip 01", "", "", RenderStatus::working(Some(0.45), "Rendering 45%  0:12")),
        RenderQueueItem::new(RenderItemId::new(2), "Clip 02", "~/Movies", "", RenderStatus::Done).revealable(true),
        RenderQueueItem::new(RenderItemId::new(3), "Clip 03", "Saved without its audio", "", RenderStatus::Done),
        RenderQueueItem::new(RenderItemId::new(4), "Clip 04", "", "", RenderStatus::failed("Disk full", None)),
    ]
}

#[story(RenderQueueList<'static>, drive = Drive::Never)]
fn render_queue_jobs_empty(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    jobs(ui, data, &[])
}
