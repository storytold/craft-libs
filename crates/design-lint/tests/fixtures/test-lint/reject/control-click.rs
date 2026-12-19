//! craft-ui-patterns' `save_for_web.rs`, which expected a Control-click to pick a slice on every system.

#[trial]
fn choosing_a_four_up_variant_applies_its_settings_and_keeps_the_slices() {
    let click_variant = |fixture: &mut Fixture, x: f32| {
        let point = point_on_variant(fixture, x);
        fixture.advance(1.0).click_at(point).advance(1.0).settle();
    };
    let quality = current(&host).quality;
    for mods in [Modifiers::CTRL, Modifiers::COMMAND, Modifiers::ALT] {
        click_variant(&mut fixture, 50.0);
        render(&mut fixture);
        fixture.hold(mods);
        click_variant(&mut fixture, 150.0);
        fixture.hold(Modifiers::NONE);
        assert_eq!(current(&host).slices, WebSlices::Selected(vec![2]), "a modified click selects the generated slice");
        assert_eq!(current(&host).quality, quality, "a modified click preserves the encode settings");
        render(&mut fixture);
    }
}

#[trial]
fn a_control_click_adds_a_row() {
    let control = Modifiers { ctrl: true, ..Modifiers::NONE };
    fixture.hold(control | Modifiers::SHIFT).hold(control).click(&row).hold(Modifiers::NONE);
    assert_eq!(selected(), 2);
}

#[cfg(test)]
mod tests {
    #[trial]
    fn a_cfg_that_names_no_system_does_not_count() {
        fixture.hold(Modifiers::CTRL).click(&row);
        assert_eq!(selected(), 2);
    }

    #[trial]
    fn another_fixture_releasing_its_keys_does_not_count() {
        first.hold(Modifiers::CTRL);
        second.hold(Modifiers::NONE);
        first.click(&row);
        assert_eq!(selected(), 2);
    }

    #[trial]
    fn a_release_in_one_branch_does_not_count() {
        fixture.hold(Modifiers::CTRL);
        if clear {
            fixture.hold(Modifiers::NONE);
        }
        fixture.click(&row);
        assert_eq!(selected(), 2);
    }

    #[trial]
    fn a_feature_is_not_a_system() {
        let count = if cfg!(feature = "testing") { 2 } else { 1 };
        fixture.hold(Modifiers::CTRL).click(&row);
        assert_eq!(selected(), count);
    }

    #[trial]
    fn a_guard_that_may_skip_the_release_does_not_count() {
        fixture.hold(Modifiers::CTRL);
        match mode {
            _ if ready && released(fixture.hold(Modifiers::NONE)) => (),
            _ => (),
        }
        fixture.click(&row);
        assert_eq!(selected(), 2);
    }
}
