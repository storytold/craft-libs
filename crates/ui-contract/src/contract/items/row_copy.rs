//! The see-through copy of the dragged rows that [`RowPreview::Rows`] shows under the pointer (8.4): the shapes the
//! dragged rows painted this pass, painted again on the ghost layer, moved by how far the pointer went from where the
//! drag started, less how far the rows themselves moved since, so a scroll under the drag keeps the grab offset.
//!
//! [`RowPreview::Rows`]: crate::contract::RowPreview::Rows

use crate::contract::collection::ListDrag;
use crate::runtime::drag;
use crate::runtime::egui::{areas, input, memory};
use crate::runtime::memory::sub;
use egui::{Context, Id, LayerId, Pos2, Rect, Shape, Vec2};

/// The dragged rows of a collection whose drag shows them, and the shapes they painted this pass, in screen space.
pub(super) struct RowCopy<K> {
    /// The collection the copy belongs to.
    list: Id,
    /// The rows the running drag carries; empty while the collection runs no drag that shows its rows.
    keys: Vec<K>,
    /// Each shape with its clip rect.
    shapes: Vec<(Rect, Shape)>,
    /// Each row taken this pass, with where it stands in screen space.
    taken: Vec<(K, Pos2)>,
    /// Where the dragged rows stood when the running drag began, kept from pass to pass.
    grabbed: Option<Grabbed<K>>,
}

/// Where the dragged rows stood, in screen space, as of the press that started the drag; a row first shown later is
/// placed back by how far the rows seen before it had moved.
#[derive(Clone)]
struct Grabbed<K> {
    /// The press the drag started from.
    origin: Pos2,
    /// Each row seen and where it stood.
    rows: Vec<(K, Pos2)>,
}

impl<K: Clone + PartialEq + Send + Sync + 'static> RowCopy<K> {
    /// The copy of the collection `list`'s dragged rows, when `shows` (its drag preview is `RowPreview::Rows`) and a row
    /// drag it started runs with the button held.
    pub(super) fn of(ctx: &Context, list: Id, shows: bool) -> Self {
        let origin = input::held_press_origin(ctx);
        let keys = shows
            .then(|| drag::active::<ListDrag<K>>(ctx))
            .flatten()
            .filter(|drag| drag.list == list && !drag::delivering(ctx) && origin.is_some())
            .map(|drag| drag.keys.clone())
            .unwrap_or_default();
        // Taken out every pass, so the rows of a drag that ended go with it.
        let grabbed = memory::take::<Grabbed<K>>(ctx, grabbed_id(list)).filter(|grabbed| !keys.is_empty() && Some(grabbed.origin) == origin);
        RowCopy { list, keys, shapes: Vec::new(), taken: Vec::new(), grabbed }
    }

    /// Where `layer`'s shapes stand before the row `key` paints, when the copy takes that row.
    pub(super) fn mark(&self, ctx: &Context, layer: LayerId, key: &K) -> Option<(usize, K)> {
        self.keys.contains(key).then(|| (ctx.graphics(|layers| layers.get(layer).map_or(0, |list| list.next_idx().0)), key.clone()))
    }

    /// Takes the shapes `layer` took since `from` ([`RowCopy::mark`]), the row at `row` in the layer's space, painted
    /// under the rows' `viewport` there: each clipped to the row, in screen space. The copy moves with the pointer, not
    /// the rows, so a clip edge the viewport set opens to the row's: a row scrolled partly or wholly out still copies whole.
    pub(super) fn take(&mut self, ctx: &Context, layer: LayerId, from: Option<(usize, K)>, row: Rect, viewport: Rect) {
        let Some((from, key)) = from else { return };
        let to_screen = areas::layer_to_screen(ctx, layer);
        self.taken.push((key, (to_screen * row).min));
        ctx.graphics(|layers| {
            let Some(list) = layers.get(layer) else { return };
            for clipped in list.all_entries().skip(from) {
                let mut shape = clipped.shape.clone();
                shape.transform(to_screen);
                self.shapes.push((to_screen * unclip(clipped.clip_rect, viewport, row), shape));
            }
        });
    }

    /// Paints the copy on the ghost layer, see-through, moved by how far the pointer went from the press that started
    /// the drag less how far the rows moved since, so the rows stay under the pointer where it grabbed them.
    pub(super) fn paint(self, ctx: &Context) {
        let RowCopy { list, keys, shapes, taken, grabbed } = self;
        if keys.is_empty() {
            return;
        }
        let Some(origin) = input::held_press_origin(ctx) else { return };
        let mut grabbed = grabbed.unwrap_or(Grabbed { origin, rows: Vec::new() });
        let moved =
            taken.iter().find_map(|(key, at)| grabbed.rows.iter().find(|(seen, _)| seen == key).map(|(_, then)| *at - *then)).unwrap_or(Vec2::ZERO);
        for (key, at) in taken {
            if !grabbed.rows.iter().any(|(seen, _)| *seen == key) {
                grabbed.rows.push((key, at - moved));
            }
        }
        memory::put(ctx, grabbed_id(list), grabbed);
        let Some(pointer) = areas::pointer_pos(ctx) else { return };
        if shapes.is_empty() {
            return;
        }
        let by: Vec2 = pointer - origin - moved;
        let mut painter = areas::ghost_painter(ctx);
        painter.multiply_opacity(craft_theme::Opacity::DRAGGED);
        for (clip, mut shape) in shapes {
            shape.translate(by);
            painter.with_clip_rect(clip.translate(by)).add(shape);
        }
    }
}

/// `clip` with each edge the rows' `viewport` set moved out to the `row`'s, then clipped to the row: a clip of the row's
/// own (a cell, a column) keeps its other edges.
fn unclip(clip: Rect, viewport: Rect, row: Rect) -> Rect {
    let open = |edge: f32, set: f32, out: f32| if (edge - set).abs() < 0.5 { out } else { edge };
    Rect::from_min_max(
        Pos2::new(open(clip.min.x, viewport.min.x, row.min.x), open(clip.min.y, viewport.min.y, row.min.y)),
        Pos2::new(open(clip.max.x, viewport.max.x, row.max.x), open(clip.max.y, viewport.max.y, row.max.y)),
    )
    .intersect(row)
}

/// Where the collection `list` keeps the rows its running drag grabbed.
fn grabbed_id(list: Id) -> Id {
    sub(list, "row_copy_grabbed")
}
