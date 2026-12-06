use super::{EngineError, Rect, Result, Session, Surface, Value, json, sel};
use photocraft_color::PixelFormat;
use photocraft_geom::TILE_SIZE;
use serde::Deserialize;

const MAX_BOXES: usize = 128;
// A visit to a 256 × 256 GRAY8 tile costs up to 64 KiB even for a one-pixel sliver.
// Budget the sum of clipped operands rather than the bounding hull of distant boxes.
const MAX_TILE_VISITS: u64 = 2048;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PixelBox {
    x: i32,
    y: i32,
    width: u32,
    height: u32,
}

fn bad(message: impl Into<String>) -> EngineError {
    EngineError::BadParams { cmd: "select.boxes".into(), msg: message.into() }
}

pub(super) fn select(s: &mut Session, p: &Value) -> Result<Value> {
    let area = s.active().ok_or(EngineError::NoDocument)?.doc.bounds();
    if p.as_object().is_none_or(|obj| obj.keys().any(|k| k != "boxes" && k != "mode")) {
        return Err(bad("expected boxes and optional mode"));
    }
    let boxes = p["boxes"].as_array().filter(|a| (1..=MAX_BOXES).contains(&a.len())).ok_or_else(|| bad("provide 1–128 boxes"))?;
    let mode = match p.get("mode").map(Value::as_str) {
        None | Some(Some("replace")) => sel::SelectionMode::Replace,
        Some(Some("add")) => sel::SelectionMode::Add,
        Some(Some("subtract")) => sel::SelectionMode::Subtract,
        Some(Some("intersect")) => sel::SelectionMode::Intersect,
        _ => return Err(bad("mode must be replace, add, subtract or intersect")),
    };
    let mut rects = Vec::with_capacity(boxes.len());
    let mut cost = 0;
    for (i, operand) in boxes.iter().enumerate() {
        let b: PixelBox = serde_json::from_value(operand.clone()).map_err(|e| bad(format!("box {}: {e}", i + 1)))?;
        if b.width == 0 || b.height == 0 {
            return Err(bad(format!("box {} has an empty extent", i + 1)));
        }
        let cut = Rect::from_xywh(b.x, b.y, b.width, b.height).intersect(&area);
        cost += cut.tile_count();
        if cost > MAX_TILE_VISITS {
            return Err(bad("combined box area exceeds the marquee tile budget"));
        }
        if !cut.is_empty() {
            rects.push(cut);
        }
    }
    // Nonstandard selection formats take a dense fallback in combine_sparse.
    let old = s.active().and_then(|d| d.doc.selection.as_ref());
    if matches!(mode, sel::SelectionMode::Add | sel::SelectionMode::Subtract)
        && old.is_some_and(|o| o.format() != PixelFormat::GRAY8 && area.size().area() > (64 << 20) / (4 * (o.channels() as u64 + 2)))
    {
        return Err(bad("selection format requires a canvas larger than the marquee tile budget"));
    }
    let mut mask = Surface::new(PixelFormat::GRAY8);
    if mode == sel::SelectionMode::Intersect {
        // Intersect with the union, not with each rectangle in succession. A
        // disjoint pair may be at opposite corners of a very large document.
        if let Some(old) = old {
            for r in rects {
                for t in r.tiles() {
                    let cut = t.rect().intersect(&r);
                    let coverage = sel::mask_from_surface(Some(old), cut);
                    mask.write_region(cut, &coverage);
                }
            }
            mask.prune();
        }
    } else {
        for r in rects {
            mask.fill_rect(r, &[1.0]);
        }
        mask = match (old, mode) {
            (Some(prev), sel::SelectionMode::Add) => sel::combine_sparse(prev, &mask, area, f32::max),
            (Some(prev), sel::SelectionMode::Subtract) => sel::combine_sparse(prev, &mask, area, |a, b| a * (1.0 - b)),
            (None, sel::SelectionMode::Subtract) => Surface::new(PixelFormat::GRAY8),
            _ => mask,
        };
    }
    let selection = on_canvas(mask, area);
    let selected = selection.is_some();
    s.edit("Rectangular Marquee", move |doc, _| {
        doc.selection = selection;
        Ok(())
    })?;
    Ok(json!({"selected":selected}))
}

/// A default-white selection can cover pixels on absent tiles. Conversely an
/// explicit tile can contain pixels entirely outside the current canvas.
pub(crate) fn on_canvas(mask: Surface, area: Rect) -> Option<Surface> {
    let default_selected = mask.default_bytes().first().copied().unwrap_or(0) != 0
        && (mask.tiles().filter(|(c, _)| !c.rect().intersect(&area).is_empty()).count() as u64) < area.tile_count();
    let selected = default_selected
        || mask.tiles().any(|(c, tile)| {
            let tr = c.rect();
            let cut = tr.intersect(&area);
            if cut.is_empty() {
                return false;
            }
            let x0 = (cut.x0 - tr.x0) as usize;
            let x1 = (cut.x1 - tr.x0) as usize;
            let bytes = tile.bytes();
            (cut.y0 - tr.y0..cut.y1 - tr.y0).any(|y| {
                let row = y as usize * TILE_SIZE as usize;
                bytes.get(row + x0..row + x1).is_some_and(|r| r.iter().any(|&v| v != 0))
            })
        });
    selected.then_some(mask)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn union_is_one_undo_and_intersection_keeps_disjoint_regions() {
        let mut s = crate::session();
        s.execute("file.new", json!({"width":768,"height":48})).unwrap();
        s.execute("select.rect", json!({"x":0,"y":4,"width":768,"height":16})).unwrap();
        let before = s.active().unwrap().doc.selection.clone();
        let steps = s.active().unwrap().history.entries().len();
        let boxes = json!([{"x":-2,"y":2,"width":10,"height":20},{"x":746,"y":6,"width":12,"height":22}]);
        s.execute("select.boxes", json!({"boxes":boxes,"mode":"intersect"})).unwrap();
        let d = s.active().unwrap();
        let mask = d.doc.selection.as_ref().unwrap();
        assert!(mask.sample_channel(2, 8, 0) > 0.9 && mask.sample_channel(750, 8, 0) > 0.9);
        assert!(mask.sample_channel(400, 8, 0) < 0.1 && mask.sample_channel(752, 25, 0) < 0.1);
        assert_eq!(d.history.entries().len(), steps + 1);
        let selected = d.doc.selection.clone();
        assert!(s.execute("select.boxes", json!({"boxes":[boxes[0],{"x":1,"y":2,"width":0,"height":2}]})).is_err());
        assert_eq!(s.active().unwrap().doc.selection, selected);
        assert!(s.undo());
        assert_eq!(s.active().unwrap().doc.selection, before);
    }
}
