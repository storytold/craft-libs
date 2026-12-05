//! The see-through copy of the dragged rows that [`RowPreview::Rows`] shows under the pointer (8.4): the shapes the
//! dragged rows painted this pass, painted again on the ghost layer, moved by how far the pointer went from where the
//! drag started.
//!
//! [`RowPreview::Rows`]: crate::contract::RowPreview::Rows

use crate::contract::collection::ListDrag;
use crate::runtime::drag;
use crate::runtime::egui::{areas, input};
use egui::{Context, Id, LayerId, Rect, Shape, Vec2};

/// The dragged rows of a collection whose drag shows them, and the shapes they painted this pass, in screen space.
pub(super) struct RowCopy<K> {
    /// The rows the running drag carries; empty while the collection runs no drag that shows its rows.
    keys: Vec<K>,
    /// Each shape with its clip rect.
    shapes: Vec<(Rect, Shape)>,
}

impl<K: Clone + PartialEq + Send + Sync + 'static> RowCopy<K> {
    /// The copy of the collection `list`'s dragged rows, when `shows` (its drag preview is `RowPreview::Rows`) and a row
    /// drag it started runs with the button held.
    pub(super) fn of(ctx: &Context, list: Id, shows: bool) -> Self {
        let keys = shows
            .then(|| drag::active::<ListDrag<K>>(ctx))
            .flatten()
            .filter(|drag| drag.list == list && !drag::delivering(ctx) && input::held_press_origin(ctx).is_some())
            .map(|drag| drag.keys.clone())
            .unwrap_or_default();
        RowCopy { keys, shapes: Vec::new() }
    }

    /// Where `layer`'s shapes stand before the row `key` paints, when the copy takes that row.
    pub(super) fn mark(&self, ctx: &Context, layer: LayerId, key: &K) -> Option<usize> {
        self.keys.contains(key).then(|| ctx.graphics(|layers| layers.get(layer).map_or(0, |list| list.next_idx().0)))
    }

    /// Takes the shapes `layer` took since `from` ([`RowCopy::mark`]), the row at `row` in the layer's space: each
    /// clipped to the row, in screen space.
    pub(super) fn take(&mut self, ctx: &Context, layer: LayerId, from: Option<usize>, row: Rect) {
        let Some(from) = from else { return };
        let to_screen = areas::layer_to_screen(ctx, layer);
        ctx.graphics(|layers| {
            let Some(list) = layers.get(layer) else { return };
            for clipped in list.all_entries().skip(from) {
                let mut shape = clipped.shape.clone();
                shape.transform(to_screen);
                self.shapes.push((to_screen * clipped.clip_rect.intersect(row), shape));
            }
        });
    }

    /// Paints the copy on the ghost layer, see-through, moved by how far the pointer went from the press that started
    /// the drag, so the rows stay under the pointer where it grabbed them.
    pub(super) fn paint(self, ctx: &Context) {
        if self.shapes.is_empty() {
            return;
        }
        let (Some(pointer), Some(origin)) = (areas::pointer_pos(ctx), input::held_press_origin(ctx)) else { return };
        let by: Vec2 = pointer - origin;
        let mut painter = areas::ghost_painter(ctx);
        painter.multiply_opacity(craft_theme::Opacity::DRAGGED);
        for (clip, mut shape) in self.shapes {
            shape.translate(by);
            painter.with_clip_rect(clip.translate(by)).add(shape);
        }
    }
}
