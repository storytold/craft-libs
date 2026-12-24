//! A reusable spatial row layout. Leaves retain display order while ancestor bounds accelerate viewport and hit queries.
use crate::{ItemLayout, NavShape, ScrollPos};
use emath::{Pos2, Rect, Vec2};
use std::sync::Arc;

#[derive(Clone, Debug)]
/// Row rectangles with ordered viewport queries and incremental bound updates.
pub struct SpatialLayout {
    levels: Arc<Vec<Vec<Rect>>>,
}

impl Default for SpatialLayout {
    fn default() -> Self {
        Self::new(Vec::new())
    }
}

impl SpatialLayout {
    /// Build a hierarchy over rows in collection order.
    pub fn new(rows: Vec<Rect>) -> Self {
        let mut levels = vec![rows];
        while levels.last().is_some_and(|level| level.len() > 1) {
            let parents = levels[levels.len() - 1].chunks(2).map(|c| c.get(1).map_or(c[0], |r| c[0].union(*r))).collect();
            levels.push(parents);
        }
        Self { levels: Arc::new(levels) }
    }
    /// Update just the moved row and its ancestors. Clones remain snapshots.
    pub fn set(&mut self, index: usize, bounds: Rect) -> bool {
        if self.levels[0].get(index).is_none_or(|r| *r == bounds) {
            return false;
        }
        let levels = Arc::make_mut(&mut self.levels);
        levels[0][index] = bounds;
        let mut at = index;
        for level in 1..levels.len() {
            at /= 2;
            let children = &levels[level - 1][2 * at..];
            let parent = children.get(1).map_or(children[0], |r| children[0].union(*r));
            if parent == levels[level][at] {
                break;
            }
            levels[level][at] = parent;
        }
        true
    }
    /// Combined document bounds of the rows.
    pub fn bounds(&self) -> Rect {
        self.levels.last().and_then(|l| l.first()).copied().unwrap_or(Rect::NOTHING)
    }
    /// Leaf bounds in the original row order.
    pub fn rows(&self) -> &[Rect] {
        &self.levels[0]
    }
    /// Append intersecting rows in their original drawing and keyboard navigation order.
    pub fn intersecting(&self, area: Rect, out: &mut Vec<usize>) {
        self.visit(area, false, |at| {
            out.push(at);
            false
        });
    }
    fn visit(&self, area: Rect, reverse: bool, mut found: impl FnMut(usize) -> bool) {
        let mut pending = vec![(self.levels.len() - 1, 0usize)];
        while let Some((level, at)) = pending.pop() {
            if !self.levels[level].get(at).is_some_and(|r| r.intersects(area)) {
                continue;
            }
            if level == 0 {
                if found(at) {
                    return;
                }
            } else {
                let left = 2 * at;
                let right = left + 1;
                let (first, last) = if reverse { (right, left) } else { (left, right) };
                pending.push((level - 1, last));
                pending.push((level - 1, first));
            }
        }
    }
}
impl ItemLayout for SpatialLayout {
    fn mirrors(&self) -> bool {
        false
    }
    fn nav(&self) -> NavShape {
        NavShape::Spatial
    }
    fn content_size(&self) -> ScrollPos {
        let size = self.bounds().size();
        ScrollPos { x: f64::from(size.x.max(0.0)), y: f64::from(size.y.max(0.0)) }
    }
    fn visible(&self, offset: ScrollPos, view: Vec2, out: &mut Vec<usize>) {
        self.intersecting(Rect::from_min_size(Pos2::new(offset.x as f32, offset.y as f32), view), out)
    }
    fn rect(&self, at: usize, offset: ScrollPos) -> Rect {
        self.rows().get(at).copied().unwrap_or(Rect::NOTHING).translate(Vec2::new(-(offset.x as f32), -(offset.y as f32)))
    }
    fn hit(&self, point: Pos2, offset: ScrollPos) -> Option<usize> {
        let p = point + Vec2::new(offset.x as f32, offset.y as f32);
        let mut hit = None;
        self.visit(Rect::from_min_max(p, p), true, |at| {
            hit = Some(at);
            true
        });
        hit
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn moving_rows_preserves_hit_order_and_recovers_previously_culled_rows() {
        let rect = |x| Rect::from_min_size(Pos2::new(x, 0.0), Vec2::splat(10.0));
        let mut layout = SpatialLayout::new(vec![rect(0.0), rect(400.0), rect(0.0)]);
        let mut hits = Vec::new();
        layout.intersecting(rect(0.0), &mut hits);
        assert_eq!(hits, [0, 2]);
        let snapshot = layout.clone();
        layout.set(2, rect(700.0));
        layout.set(1, rect(0.0));
        assert_eq!(layout.hit(Pos2::new(5.0, 5.0), ScrollPos::default()), Some(1));
        assert_eq!(snapshot.hit(Pos2::new(5.0, 5.0), ScrollPos::default()), Some(2));
    }
}
