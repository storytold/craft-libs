//! The slider rows of RAW Develop stand close together (photocraft#8195).

use craft_imaging::ui::raw_develop::RawFilmItem;
use craft_ui::runtime::access::Role;
use craft_ui::testing::trial;

use super::raw_develop_sync::{Harness, NAMES, open_with, settings};

#[trial]
fn a_slider_row_is_less_than_fifty_points_high() {
    let harness = Harness::new(open_with(settings(0.0, 0.0), NAMES.map(RawFilmItem::new)));
    let top = |name: &str| harness.named(Role::SLIDER, name).expect("the Light section has the slider").rect.top();
    let rows = ["Exposure", "Contrast", "Highlights"].map(top);
    for pair in rows.windows(2) {
        let pitch = pair[1] - pair[0];
        assert!(pitch > 30.0 && pitch < 50.0, "rows are close, and one does not cover the next: {pitch}");
    }
}
