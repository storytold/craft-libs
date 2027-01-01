//! craft-ui-patterns' `save_for_web.rs`, expecting what macOS does with a Control-click.

#[trial]
fn choosing_a_four_up_variant_applies_its_settings_and_keeps_the_slices() {
    let click_variant = |fixture: &mut Fixture, x: f32| {
        let point = point_on_variant(fixture, x);
        fixture.advance(1.0).click_at(point).advance(1.0).settle();
    };
    let mac = craft_ui::runtime::windows::os_of(fixture.ctx()) == craft_host::target::Os::Mac;
    for mods in [Modifiers::CTRL, Modifiers::COMMAND, Modifiers::ALT] {
        fixture.hold(mods);
        click_variant(&mut fixture, 150.0);
        fixture.hold(Modifiers::NONE);
        let picked = if mac && mods == Modifiers::CTRL { 1 } else { 2 };
        assert_eq!(current(&host).slices, WebSlices::Selected(vec![picked]), "a modified click ({mods:?}) selects the generated slice");
    }
}

#[cfg(not(target_os = "macos"))]
#[trial]
fn a_control_click_adds_a_row() {
    fixture.hold(Modifiers::CTRL).click(&row);
    assert_eq!(selected(), 2);
}

#[cfg(windows)]
mod windows_only {
    #[trial]
    fn a_control_click_adds_a_row() {
        fixture.hold(Modifiers::CTRL).click(&row);
        assert_eq!(selected(), 2);
    }
}

/// Command or Alt beside Control keeps the click primary on macOS, and so does releasing Control first.
#[trial]
fn clicks_that_are_primary_on_every_system() {
    fixture.hold(Modifiers::CTRL | Modifiers::COMMAND).click(&row);
    fixture.hold(Modifiers { ctrl: true, command: true, ..Modifiers::NONE }).click(&row);
    fixture.hold(Modifiers::CTRL).key(Key::A, Modifiers::CTRL).hold(Modifiers::NONE).click(&row);
    first.hold(Modifiers::CTRL);
    second.click(&row);
    match mode {
        Mode::Plain => first.hold(Modifiers::NONE),
        Mode::Shift => first.hold(Modifiers::SHIFT),
    };
    first.click(&row);
    first.hold(Modifiers::CTRL);
    match mode {
        _ if released(first.hold(Modifiers::NONE)) => (),
        _ => (),
    }
    first.click(&row);
    first.hold(Modifiers::CTRL);
    if skipped() {
        return;
    } else {
        first.hold(Modifiers::NONE);
    }
    first.click(&row);
    assert_eq!(selected(), 1);
}
