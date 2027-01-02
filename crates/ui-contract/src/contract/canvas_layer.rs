//! `CanvasLayer`: where a canvas control paints among the canvas's controls, apart from where its presses rank.

use super::{Internal, Meta};
use crate::primitives::PaintSlot;
use crate::runtime::env::{AppValues, EnvValue};

/// Where a canvas control (`#[component(canvas_control)]`) paints. Its presses rank by show order whatever its layer: a
/// control shown later still takes a press on a place it shares with an earlier one.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum CanvasLayer {
    /// Over the controls shown before it, under those shown after it.
    #[default]
    Shown,
    /// Under every control the canvas body shows and over its picture: guides and contours a later control lays its
    /// handles on. Outside a canvas that reserves the layer, the control paints as `Shown`.
    UnderControls,
}

/// The setters of a canvas control, which `#[component(canvas_control)]` implements.
pub trait CanvasControl: Meta + Sized {
    /// Paints the control at `layer` among the canvas's controls; its presses keep its show order.
    fn canvas_layer(mut self, layer: CanvasLayer) -> Self {
        self.common_mut(Internal::new()).canvas_layer = layer;
        self
    }
}

/// The slot a canvas reserved this pass for its `UnderControls` layer.
#[derive(Clone, Copy, Debug, Default, PartialEq, crate::contract::MemoProps)]
#[memo_props(every_pass = "a slot the canvas reserves each pass")]
pub(crate) struct CanvasUnderlay(pub(crate) Option<PaintSlot>);

impl EnvValue for CanvasUnderlay {
    const KEYED_WHEN_READ: bool = true;

    fn root() -> Self {
        CanvasUnderlay(None)
    }
}

/// Publishes the slot a canvas reserved for its `UnderControls` layer (or none) to the canvas's body.
pub fn publish_canvas_underlay(values: &mut AppValues, slot: Option<PaintSlot>) {
    values.set(CanvasUnderlay(slot));
}
