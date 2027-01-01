//! Safe margins: the edge marks that find the centre lines from the sides of the frame.

use craft_behavior::kurbo::Rect;
use craft_ui::canvas_controls::SafeMargins;
use craft_ui::testing::trial;

/// Each edge mark stands on a centre line at the middle of a side and crosses both zones' edges there, reaching a
/// little past each; with no zone there is nothing to mark.
#[trial]
fn edge_marks_cross_both_zones_at_the_middle_of_each_side() {
    let document = Rect::new(0.0, 0.0, 1920.0, 1080.0);
    let centre = document.center();
    let lines = SafeMargins::new("Safe margins").edge_marks().edge_mark_lines(document);
    assert_eq!(lines.len(), 4, "four marks");
    let mut sides: Vec<&str> = lines
        .iter()
        .map(|line| {
            let mid = line.midpoint();
            if (line.p0.x - line.p1.x).abs() < 1e-9 {
                if mid.y < centre.y { "top" } else { "bottom" }
            } else if mid.x < centre.x {
                "left"
            } else {
                "right"
            }
        })
        .collect();
    sides.sort_unstable();
    assert_eq!(sides, ["bottom", "left", "right", "top"], "one mark on each side");
    // Each zone's edge, out from the centre along the mark's axis.
    let crosses = |from: f64, to: f64, edge: f64| from.min(to) < edge && edge < from.max(to);
    for line in &lines {
        let (p0, p1) = (line.p0, line.p1);
        let vertical = (p0.x - p1.x).abs() < 1e-9;
        if vertical {
            assert!((p0.x - centre.x).abs() < 1e-9, "a top or bottom mark stands on the vertical centre line: {line:?}");
            let side = if p0.y < centre.y { -1.0 } else { 1.0 };
            for zone in [0.9, 0.8] {
                let edge = centre.y + side * document.height() * zone / 2.0;
                assert!(crosses(p0.y, p1.y, edge), "the mark {line:?} crosses the {zone} zone's edge at {edge}");
            }
        } else {
            assert!((p0.y - centre.y).abs() < 1e-9, "a side mark stands on the horizontal centre line: {line:?}");
            let side = if p0.x < centre.x { -1.0 } else { 1.0 };
            for zone in [0.9, 0.8] {
                let edge = centre.x + side * document.width() * zone / 2.0;
                assert!(crosses(p0.x, p1.x, edge), "the mark {line:?} crosses the {zone} zone's edge at {edge}");
            }
        }
        assert!(document.contains(p0) && document.contains(p1), "the mark {line:?} stays on the document");
    }
    // With one zone each mark reaches the same document distance past its edge on both axes.
    let single = SafeMargins::new("Safe margins").zones(&[0.9]).edge_mark_lines(document);
    let overhang = |line: &craft_behavior::kurbo::Line| {
        let (far, half) = if (line.p0.x - line.p1.x).abs() < 1e-9 {
            ((line.p1.y - centre.y).abs(), document.height() / 2.0)
        } else {
            ((line.p1.x - centre.x).abs(), document.width() / 2.0)
        };
        far - half * 0.9
    };
    let (first, rest) = (overhang(&single[0]), single.iter().map(overhang).collect::<Vec<_>>());
    assert!(first > 0.0 && rest.iter().all(|o| (o - first).abs() < 1e-6), "one zone: an equal overhang on every side: {rest:?}");
    assert!(SafeMargins::new("Safe margins").zones(&[]).edge_mark_lines(document).is_empty(), "no zone, no mark");
}
