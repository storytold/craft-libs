//! Stories of `EyedropperBar`.

use super::{EyedropperBar, EyedropperOptions, EyedropperTool, SampleSize, SampleSizeSelect};
use craft_behavior::{CanvasView, kurbo::Point};
use craft_ui::bars::{Bar, BarKind};
use craft_ui::canvas::{Canvas, ToolHost, tool_pass};
use craft_ui::contract::{Show as _, ShowContainer as _};
use craft_ui::display::Text;
use craft_ui::testing::{Drive, Fixture, StoryData, StoryOutput, stage, story};
use egui::{Key, Modifiers, Ui};

#[story(SampleSizeSelect<'static>, covers = [], drive = Drive::Never)]
fn sample_size_select(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let (size, size_at) = data.value_at("size", SampleSize::Point);
    StoryOutput::from(SampleSizeSelect::new(size_at.bind(size)).show(ui))
}

#[story(EyedropperBar<'static>, covers = [], drive = Drive::Never)]
fn eyedropper_bar(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let options = data.value("options", EyedropperOptions::default());
    let shown = Bar::new("Eyedropper options", BarKind::Options).show(ui, |ui, _| EyedropperBar::new(&mut *options).show(ui));
    match shown.inner {
        Some(output) => StoryOutput::from(output),
        None => StoryOutput::from(shown.output),
    }
}

fn dismiss_eyedropper(fixture: &mut Fixture) {
    if let Some(canvas) = fixture.by_label("Document") {
        fixture.click_at(canvas.center());
    }
    fixture.key(Key::Escape, Modifiers::NONE).settle();
}

#[story(Canvas, covers = [], drive = Drive::Custom(dismiss_eyedropper))]
fn eyedropper_dismissed_by_escape(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let room = stage(ui);
    let view = CanvasView::new(room, Point::new(f64::from(room.width()) / 2.0, f64::from(room.height()) / 2.0), 1.0);
    let dismissed = data.value("dismissed", false);
    let mut tool = EyedropperTool::new(EyedropperOptions::default(), |_, _, _| None).escape_dismisses();
    let canvas = Canvas::new("Document").view(view).show_at(ui, room, |ui, body| {
        if let Some(pass) = tool_pass(&body.env) {
            let _ = ToolHost::new().enabled(body.resolved.enabled).run(ui, &pass, &mut tool);
        }
    });
    *dismissed |= tool.cancelled();
    Text::new(format!("Dismissed: {}", *dismissed)).show(ui);
    canvas.output.into()
}
