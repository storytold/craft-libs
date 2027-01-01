//! The egui behaviours the runtime relies on, as scenarios on a bare egui context: the `egui_surface` trials
//! assert on what they return.

pub use crate::runtime::egui::surface::{
    HookFacts, LayerOrder, PassFacts, PressHits, child_viewport_hooks, discard_passes, focus_survives_escape, layer_order, preset_style_direction,
    press_hits, registered_parent_owns_member_node,
};

#[cfg(feature = "suite")]
#[crate::testing::trial]
fn active_surface_limits_restore_same_layer_and_release_on_return_and_unwind() {
    use crate::primitives::{limit_surfaces, surface_limit};
    use crate::runtime::egui::areas::{Tier, layer_of};
    use crate::runtime::memory::global;
    use egui::{Context, Pos2, Rect, Vec2};

    let ctx = Context::default();
    let layer = layer_of(Tier::Foreground, global("surface limit trial", "outer"));
    let outer = Rect::from_min_size(Pos2::ZERO, Vec2::splat(100.0));
    let inner = outer.shrink(10.0);
    {
        let _outer = limit_surfaces(&ctx, layer, Some(outer));
        {
            let _inner = limit_surfaces(&ctx, layer, Some(inner));
            assert_eq!(surface_limit(&ctx, layer), Some(inner));
        }
        assert_eq!(surface_limit(&ctx, layer), Some(outer), "a nested registration restores its layer");
        {
            let _unclipped = limit_surfaces(&ctx, layer, None);
            assert_eq!(surface_limit(&ctx, layer), None);
        }
        assert_eq!(surface_limit(&ctx, layer), Some(outer), "an unclipped nested scope restores its layer");
    }
    assert_eq!(surface_limit(&ctx, layer), None, "a completed host leaves no limit");
    let returned = || {
        let _limit = limit_surfaces(&ctx, layer, Some(inner));
        surface_limit(&ctx, layer)
    };
    assert_eq!(returned(), Some(inner));
    assert_eq!(surface_limit(&ctx, layer), None, "return releases the registration");
    let unwound = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _limit = limit_surfaces(&ctx, layer, Some(inner));
        std::panic::resume_unwind(Box::new("surface scope"));
    }));
    assert!(unwound.is_err());
    assert_eq!(surface_limit(&ctx, layer), None, "unwind releases the registration");
}

#[cfg(feature = "suite")]
#[crate::testing::trial]
fn active_surface_limits_keep_ancestors_available_while_descendants_run() {
    use crate::primitives::{limit_surfaces, surface_limit};
    use crate::runtime::egui::areas::{Tier, layer_of};
    use crate::runtime::memory::global;
    use egui::{Context, Pos2, Rect, Vec2};

    let ctx = Context::default();
    let layer = layer_of(Tier::Foreground, global("surface limit trial", "ancestor"));
    let outer = Rect::from_min_size(Pos2::ZERO, Vec2::splat(100.0));
    let mut guards = vec![limit_surfaces(&ctx, layer, Some(outer))];
    for index in 0..33 {
        guards.push(limit_surfaces(&ctx, layer_of(Tier::Foreground, global("surface limit descendant", index)), Some(outer.shrink(10.0))));
    }
    assert_eq!(surface_limit(&ctx, layer), Some(outer), "an ancestor stays available while its descendants run");
    drop(guards);
    assert_eq!(surface_limit(&ctx, layer), None, "completed hosts leave no limit");
    for index in 0..33 {
        assert_eq!(surface_limit(&ctx, layer_of(Tier::Foreground, global("surface limit descendant", index))), None);
    }
}
