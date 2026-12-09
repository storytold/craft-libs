//! `AdjustmentKind::icon`: an id missing from the catalog paints nothing and raises no error, and the ids are built
//! in a match, which the workspace's icon-id sweep does not read.

use std::collections::HashSet;

use craft_imaging::ui::adjust::AdjustmentKind;
use craft_ui::primitives::has_icon;
use craft_ui::testing::trial;

/// Every kind's glyph is in the catalog and is its own, so the Adjustments panel's buttons and the Layers panel's
/// adjustment rows tell the kinds apart.
#[trial]
fn every_adjustment_kind_has_its_own_catalog_glyph() {
    let mut seen = HashSet::new();
    for kind in AdjustmentKind::ALL {
        let icon = kind.icon();
        assert!(has_icon(&icon), "{kind:?}: {} is not in the catalog", icon.name());
        assert!(seen.insert(icon.name().to_owned()), "{kind:?} shares {} with another kind", icon.name());
    }
}
