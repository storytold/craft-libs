//! The Grid guide as the overlay paints it: square cells of 48 screen points centred in the frame, at every zoom, also
//! once the frame reaches past the screen (photocraft#17671).

use super::{CropBox, CropGuide, GuideShow, Point, RECT, Rig, Setup, trial};
use craft_behavior::CanvasView;

/// The reference application's cell: 48 screen points at every zoom.
const CELL: f32 = 48.0;

#[trial]
fn the_grid_guide_paints_48_point_cells_centred_at_every_zoom() {
    for zoom in [0.5, 1.0, 2.0, 8.0, 32.0] {
        let mut setup = Setup::new();
        setup.guide = Some((CropGuide::Grid, 0));
        setup.guide_show = GuideShow::Always;
        setup.view = CanvasView::new(egui::Rect::ZERO, Point::new(200.0, 150.0), zoom);
        let mut rig = Rig::new(CropBox::upright(RECT), setup);
        rig.frame(Vec::new());
        let look = rig.look();
        let mut xs: Vec<f32> = look.guides.iter().filter(|(a, b)| (a.x - b.x).abs() < 1e-3).map(|(a, _)| a.x).collect();
        xs.sort_by(f32::total_cmp);
        assert!(xs.len() >= 2, "{zoom}x: the Grid guide shows several upright lines: {xs:?}");
        // A line sits on a pixel centre, so a gap may be up to a pixel off the cell.
        for gap in xs.windows(2).map(|p| p[1] - p[0]) {
            assert!((gap - CELL).abs() <= 1.0, "{zoom}x: the cells are {CELL} points wide, not {gap}: {xs:?}");
        }
        assert!(look.through_centre(), "{zoom}x: the cells are centred, a line runs through the frame's middle");
    }
}
