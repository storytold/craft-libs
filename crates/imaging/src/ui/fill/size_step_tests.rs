use super::{FillToolOptions, SelectionOperation};
use craft_ui::testing::trial;

fn options(brush_size: f64) -> FillToolOptions {
    FillToolOptions { brush_add: true, brush_size, lasso: SelectionOperation::New, grow_by: FillToolOptions::GROW_BY }
}

#[trial]
fn bracket_steps_sampling_brush_by_five_pixels() {
    let mut brush = options(40.0);
    for (larger, size) in [(true, 45.0), (true, 50.0), (false, 45.0)] {
        brush.step_size(larger);
        assert_eq!(brush.brush_size, size);
    }

    for (start, larger, size) in [(10.0, false, 5.0), (10.0, true, 15.0), (100.0, false, 95.0), (100.0, true, 105.0)] {
        let mut brush = options(start);
        brush.step_size(larger);
        assert_eq!(brush.brush_size, size);
    }
}

#[trial]
fn bracket_keeps_percentage_steps_and_size_limits_outside_the_middle_range() {
    for (start, larger, size) in
        [(1.0, false, 1.0), (8.0, false, 7.0), (8.0, true, 9.0), (120.0, false, 108.0), (120.0, true, 132.0), (5000.0, true, 5000.0)]
    {
        let mut brush = options(start);
        brush.step_size(larger);
        assert_eq!(brush.brush_size, size);
    }
}
