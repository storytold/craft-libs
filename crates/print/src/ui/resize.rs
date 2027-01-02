use craft_behavior::{AccessAction, CursorIcon, NavMove, PartKey, PointerButton, PressPhase};
use craft_ui::contract::{Cx, Focus as _, Pointer as _};
use egui::{Pos2, Rect, Vec2};

use super::{Placement, PrintPreview};

/// A corner of the image box in preview coordinates, with the origin at the paper's upper left.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum PrintCorner {
    /// The top-left corner.
    TopLeft,
    /// The top-right corner.
    TopRight,
    /// The bottom-right corner.
    BottomRight,
    /// The bottom-left corner.
    BottomLeft,
}

impl PrintCorner {
    pub(super) const ALL: [Self; 4] = [Self::TopLeft, Self::TopRight, Self::BottomRight, Self::BottomLeft];

    /// The corner being moved.
    pub fn point(self, image: Rect) -> Pos2 {
        match self {
            Self::TopLeft => image.left_top(),
            Self::TopRight => image.right_top(),
            Self::BottomRight => image.right_bottom(),
            Self::BottomLeft => image.left_bottom(),
        }
    }

    /// The diagonally opposite corner that stays fixed during the resize.
    pub fn anchor(self, image: Rect) -> Pos2 {
        match self {
            Self::TopLeft => image.right_bottom(),
            Self::TopRight => image.left_bottom(),
            Self::BottomRight => image.left_top(),
            Self::BottomLeft => image.right_top(),
        }
    }

    pub(super) fn key(self) -> PartKey {
        PartKey::new(match self {
            Self::TopLeft => "resize-top-left",
            Self::TopRight => "resize-top-right",
            Self::BottomRight => "resize-bottom-right",
            Self::BottomLeft => "resize-bottom-left",
        })
    }

    pub(super) fn cursor(self) -> CursorIcon {
        match self {
            Self::TopLeft | Self::BottomRight => CursorIcon::ResizeNwSe,
            Self::TopRight | Self::BottomLeft => CursorIcon::ResizeNeSw,
        }
    }
}

/// A resize proposal in paper points. The host determines the permitted scale and updates its layout.
/// During a pointer drag, every proposal carries the same starting box and the total travel from the press.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct PrintResize {
    /// The image box from the start of the gesture.
    pub image: Rect,
    /// The corner moved by the gesture.
    pub corner: PrintCorner,
    /// Displacement in paper points, with X increasing right and Y increasing down.
    pub delta: Vec2,
    /// The gesture ended, or the proposal is a discrete keyboard or accessibility step.
    pub finished: bool,
    /// The drag was interrupted. Restore the starting image box and discard the gesture.
    /// A cancelled proposal is always finished and has zero displacement.
    pub cancelled: bool,
}

#[derive(Clone, Copy, Debug)]
struct Drag {
    image: Rect,
    corner: PrintCorner,
    place: Placement,
    last: Vec2,
}

#[derive(Clone, Debug, Default)]
pub(super) struct ResizeMemory {
    drag: Option<Drag>,
}

impl ResizeMemory {
    pub(super) fn cancel(&mut self) -> Option<PrintResize> {
        let drag = self.drag.take()?;
        Some(PrintResize { image: drag.image, corner: drag.corner, delta: Vec2::ZERO, finished: true, cancelled: true })
    }
}

pub(super) fn update(cx: &mut Cx<'_, PrintPreview<'_>>, state: &mut ResizeMemory, place: Placement, image: Rect) -> Option<PrintResize> {
    for corner in PrintCorner::ALL {
        let Some(result) = cx.part_if_declared(corner.key()) else { continue };
        let phase = result.press.phase;
        if let PressPhase::Down { start, .. } = phase
            && start.button == PointerButton::Primary
        {
            cx.focus_part(corner.key());
        }
        if let PressPhase::DragStart { start, .. } = phase
            && start.button == PointerButton::Primary
        {
            state.drag = Some(Drag { image, corner, place, last: Vec2::ZERO });
        }
        let drag = state.drag.filter(|drag| drag.corner == corner);
        if let Some(drag) = drag {
            if drag.place != place || matches!(phase, PressPhase::Cancel { .. } | PressPhase::Idle | PressPhase::Hover) {
                return state.cancel();
            } else if let PressPhase::DragStart { start, pos, .. } | PressPhase::Drag { start, pos, .. } | PressPhase::Release { start, pos, .. } =
                phase
                && start.button == PointerButton::Primary
            {
                let finished = matches!(phase, PressPhase::Release { .. });
                let delta = (pos - start.origin) / drag.place.scale;
                if !delta.is_finite() {
                    // An invalid update can recover, but a release must terminate the host's gesture.
                    return if finished { state.cancel() } else { None };
                }
                if !finished && delta == drag.last {
                    return None;
                }
                state.drag = if finished { None } else { Some(Drag { last: delta, ..drag }) };
                return Some(PrintResize { image: drag.image, corner, delta, finished, cancelled: false });
            }
        }
    }

    for corner in PrintCorner::ALL {
        if let Some(request) = cx.intents().take_access_where(|request| {
            matches!(request.action, AccessAction::Increment | AccessAction::Decrement) && request.target == Some(corner.key().into())
        }) {
            let step = if request.action == AccessAction::Increment { 1.0 } else { -1.0 };
            return Some(resize_step(image, corner, step));
        }
    }
    let focused = cx.active_part()?;
    let corner = PrintCorner::ALL.into_iter().find(|corner| focused.key == corner.key())?;
    // Page and boundary keys belong to the surrounding scroll owner.
    let (direction, _) =
        cx.intents().take_move_where(|direction, _| matches!(direction, NavMove::Forward | NavMove::Up | NavMove::Back | NavMove::Down))?;
    let step = if matches!(direction, NavMove::Forward | NavMove::Up) { 1.0 } else { -1.0 };
    Some(resize_step(image, corner, step))
}

fn resize_step(image: Rect, corner: PrintCorner, points: f32) -> PrintResize {
    let delta = (corner.point(image) - corner.anchor(image)).normalized() * points;
    PrintResize { image, corner, delta, finished: true, cancelled: false }
}
