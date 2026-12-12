//! Stories of the Path Options popover.

use super::{BezierOverlay, EditSubpath, PathOptionsPopover, PathOptionsSettings, PenEvent, PenMode, PenShape, PenTool};
use craft_behavior::kurbo::{Point, Rect};
use craft_behavior::{CanvasView, EditEvent};
use craft_keymap::Mods;
use craft_theme::Srgba;
use craft_ui::testing::canvas_story::{StoryPicture, StoryShape, paint_shapes};
use craft_ui::testing::{Drive, StoryData, StoryHost, StoryOutput, ToolScript, ToolStory, story, story_tool, tool_story};
use egui::{Color32, Ui};

fn pen_story(ui: &mut Ui, data: &mut StoryData, shape: PenShape, mode: PenMode) -> StoryOutput {
    let object = StoryShape::filled(&Rect::new(180.0, 100.0, 460.0, 300.0), Color32::from_rgb(100, 150, 180));
    let picture = StoryPicture::new(640, 400, move |p| paint_shapes(std::slice::from_ref(&object), Color32::TRANSPARENT, p));
    let kept = story_tool(data, PenTool::new);
    kept.borrow_mut().shape(shape).mode(mode);
    let script = ToolScript::new(2.0)
        .click(Point::new(200.0, 130.0), Mods::default())
        .click(Point::new(400.0, 130.0), Mods::default())
        .click(Point::new(300.0, 280.0), Mods::default());
    let body = |ui: &mut Ui, _: egui::Rect, _: &CanvasView, tool: &mut PenTool, _: &mut EditSubpath, host: &StoryHost| {
        let _ = host.run(ui, tool);
    };
    tool_story(ui, data, ToolStory::new("Document", &picture).play(script), PenTool::new, EditSubpath::default(), body, |run| {
        for event in run.tool.take_events() {
            match event {
                PenEvent::Edit(EditEvent::Update { value, .. }) => *run.document = value,
                PenEvent::Edit(EditEvent::Commit { after, .. }) => *run.document = after,
                _ => {}
            }
        }
        StoryOutput::default()
    })
}

#[story(BezierOverlay<'static>, covers = [], drive = Drive::Never)]
fn pen_closed_shape(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    pen_story(ui, data, PenShape::Closed { min_anchors: 3 }, PenMode::Pen)
}

#[story(BezierOverlay<'static>, covers = [], drive = Drive::Never)]
fn pen_corners(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    pen_story(ui, data, PenShape::Open, PenMode::Corners)
}

/// The colour the popover's swatch shows while the settings hold none.
fn line_color() -> Srgba {
    Srgba::rgb(0.0, 0.5, 1.0)
}

#[story(PathOptionsPopover<'static>, covers = [Default], drive = Drive::Never)]
fn path_options_defaults(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let mut open = *data.value("open", false);
    let (settings, settings_at) = data.value_at("defaults", PathOptionsSettings::default());
    let shown = PathOptionsPopover::new("Path Options", settings_at.bind(&mut *settings)).default_color(line_color()).show(ui, &mut open);
    *data.value("open", false) = open;
    shown.into()
}

#[story(PathOptionsPopover<'static>, covers = [], drive = Drive::Never)]
fn path_options_with_a_color(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let mut open = *data.value("open-set", false);
    let (settings, settings_at) = data.value_at(
        "set",
        PathOptionsSettings { rubber_band: true, color: Some([200, 40, 40]), thickness: Some(2.0), ..PathOptionsSettings::default() },
    );
    let shown = PathOptionsPopover::new("Path Options", settings_at.bind(&mut *settings)).show(ui, &mut open);
    *data.value("open-set", false) = open;
    shown.into()
}
