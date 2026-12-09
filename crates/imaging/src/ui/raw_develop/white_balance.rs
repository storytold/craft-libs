//! The White Balance tool: a click on the picture asks for the white balance that makes the spot neutral. The tool
//! only reports where the click landed; the workspace asks the source and applies the answer.

use craft_behavior::{CancelReason, Cursor, IconId, PaintedCursor};
use craft_ui::canvas::{CanvasTool, ToolAction, ToolContext, ToolPath, ToolPointer};
use craft_ui::primitives::Draw;
use egui::Vec2;

/// The side of the sampled spot in screen points, so the spot covers what the pointer covers at every zoom.
const SPOT_SIDE: f32 = 5.0;
/// The side of the spot the automation surface samples, in document pixels.
pub(super) const DEFAULT_SIDE: f64 = 5.0;
/// The pipette icon's tip, in the icon's own 24-unit box.
const HOTSPOT: [f32; 2] = [2.0, 22.0];

/// A click of the tool: the spot to make neutral.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Spot {
    /// The spot's centre in document pixels.
    pub(super) at: [f64; 2],
    /// The spot's side in document pixels.
    pub(super) side: f64,
}

/// The White Balance tool, owned by the workspace across passes. A press and release on the canvas reports the spot
/// under the release; Escape drops the press.
#[derive(Debug, Default)]
pub(super) struct WhiteBalanceTool {
    pressed: bool,
    spots: Vec<Spot>,
}

impl WhiteBalanceTool {
    /// The spots clicked since the last call.
    pub(super) fn take_spots(&mut self) -> Vec<Spot> {
        std::mem::take(&mut self.spots)
    }
}

impl CanvasTool for WhiteBalanceTool {
    fn press(&mut self, _: &ToolPointer, cx: &mut ToolContext<'_>) -> ToolAction {
        if cx.space().is_none() {
            return ToolAction::Ignored;
        }
        self.pressed = true;
        ToolAction::Claimed
    }

    fn drag(&mut self, _: &ToolPointer, _: &mut ToolContext<'_>) {}

    fn release(&mut self, pointer: &ToolPointer, cx: &mut ToolContext<'_>) {
        if !std::mem::take(&mut self.pressed) {
            return;
        }
        let Some(space) = cx.space() else { return };
        let at = space.view.to_doc(pointer.pos);
        self.spots.push(Spot { at: [at.x, at.y], side: space.view.doc_len(SPOT_SIDE) });
    }

    fn cancel(&mut self, _: CancelReason, _: &mut ToolContext<'_>) {
        self.pressed = false;
    }

    fn paint(&self, _: &Draw<'_>, _: &ToolContext<'_>) {}

    /// The pipette, or the crosshair when the precise cursor is on.
    fn cursor(&self, cx: &ToolContext<'_>) -> Cursor {
        if cx.precise() { PaintedCursor::Crosshair.into() } else { PaintedCursor::tool(IconId::new("eyedropper"), Vec2::from(HOTSPOT), None).into() }
    }

    fn autoscrolls(&self) -> bool {
        false
    }

    /// Without a pointer, the white balance is set with the sliders the click sets.
    fn command_form(&self) -> ToolPath {
        ToolPath::Command("the Temperature and Tint sliders")
    }
}
