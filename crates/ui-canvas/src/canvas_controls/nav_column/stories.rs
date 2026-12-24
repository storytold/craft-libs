//! Stories of `NavColumn`: the navigation buttons at the canvas's top end corner.

use super::{BUTTON, NavColumn, NavColumnButton, NavColumnOutput};
use crate::canvas::testing::canvas_story::on_canvas;
use crate::contract::{Props as _, Show as _};
use crate::runtime::env::Env;
use crate::testing::{Drive, Fixture, Grip, StoryData, StoryOutput, story};
use craft_behavior::{IconId, Proposal};
use egui::{Rect, Ui, Vec2};

craft_ui::words! {
    /// The readout of the drag story.
    #[non_exhaustive]
    pub(crate) struct NavColumnStoryWords {
        /// The last drag: `{phase}` its gesture phase, `{button}` the button's name, `{x}` and `{y}` the movement.
        last_drag: template "navColumnStory.lastDrag" = "{phase} on {button}: moved {x}, {y}";
        /// The readout before any drag.
        no_drag: "navColumnStory.noDrag" = "No drag yet";
    }
}

/// The buttons of a 3D view: orbit, pan and zoom.
fn three() -> Vec<NavColumnButton> {
    vec![
        NavColumnButton::new(IconId::new("rotate_cw"), "Orbit"),
        NavColumnButton::new(IconId::new("hand"), "Pan"),
        NavColumnButton::new(IconId::new("zoom_in"), "Zoom"),
    ]
}

/// The buttons of a flat view, which has no orbit: pan and zoom.
fn two() -> Vec<NavColumnButton> {
    vec![NavColumnButton::new(IconId::new("hand"), "Pan"), NavColumnButton::new(IconId::new("zoom_in"), "Zoom")]
}

/// Shows a column of `buttons` at the top end corner of the canvas rect `area`, at its measured size, kept the section
/// gap from the canvas's edges, as an app places it.
fn show_column(ui: &mut Ui, area: Rect, buttons: &[NavColumnButton]) -> NavColumnOutput {
    let env = Env::of(ui);
    let inset = env.tokens.space.gap.section;
    let mut column = NavColumn::new("Navigation", buttons).with_changes(ui);
    let size = column.measure_in(ui, Proposal::Ideal);
    let x = if env.direction.is_rtl() { area.left() + inset } else { area.right() - inset - size.x };
    column.show_at(ui, Rect::from_min_size(egui::pos2(x, area.top() + inset), size))
}

#[story(NavColumn<'static>, covers = [Default], drive = Drive::Never)]
fn three_buttons(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    let buttons = three();
    on_canvas(ui, |ui, area, _| show_column(ui, area, &buttons))
}

#[story(NavColumn<'static>, covers = [], drive = Drive::Never)]
fn two_buttons(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    let buttons = two();
    on_canvas(ui, |ui, area, _| show_column(ui, area, &buttons))
}

/// Rests the pointer on the first button, long enough for its tooltip. The button is found by the label the story gives
/// it, taken from the same list the story shows, so a renamed button still matches.
fn hover_first(fixture: &mut Fixture) {
    let Some(first) = three().into_iter().next() else { return };
    if let Some(target) = fixture.by_label(first.label.as_str()) {
        fixture.frame(vec![crate::testing::pointer::moved(target.center())]);
        fixture.idle(8);
    }
}

/// The pointer resting on the first button: its hover plate, its name as a tooltip and the grab cursor.
#[story(NavColumn<'static>, covers = [], drive = Drive::Custom(hover_first))]
fn hovered(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    let buttons = three();
    on_canvas(ui, |ui, area, _| show_column(ui, area, &buttons))
}

/// A drag held on the first button: it takes the accent plate until the release.
#[story(NavColumn<'static>, covers = [], drive = Drive::Drag(Grip::part(BUTTON.at(0)).toward(Vec2::new(0.0, 1.0))))]
fn pressed(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    let buttons = three();
    on_canvas(ui, |ui, area, _| show_column(ui, area, &buttons))
}

/// A drag on the first button: the readout shows the last phase, button and movement the column reported.
#[story(NavColumn<'static>, covers = [], drive = Drive::Drag(Grip::part(BUTTON.at(0)).toward(Vec2::new(0.0, 1.0))))]
fn drag_reports_delta(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let buttons = three();
    let words = Env::of(ui).words::<NavColumnStoryWords>();
    let mut last = None;
    let output = on_canvas(ui, |ui, area, _| {
        let shown = show_column(ui, area, &buttons);
        last = shown.drag.or(last);
        shown
    });
    let readout = data.value("last drag", String::new());
    if let Some(drag) = last {
        // The phase shows by its API name, which is what a reader of this story looks for.
        let phase = format!("{:?}", drag.phase);
        let name = buttons.get(drag.button).map_or("", |button| button.label.as_str());
        let (x, y) = (format!("{:.1}", drag.delta.x), format!("{:.1}", drag.delta.y));
        *readout = craft_i18n::fmt(words.last_drag.as_str(), &[("phase", &phase), ("button", name), ("x", &x), ("y", &y)]);
    }
    let text = if readout.is_empty() { words.no_drag.as_str().to_owned() } else { readout.clone() };
    output.readout(text)
}
