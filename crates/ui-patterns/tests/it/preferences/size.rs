//! The size the preferences window opens at.

use craft_ui::contract::{Bind, LeastWidth, Role};
use craft_ui::patterns::preferences::{
    MIN_SIZE, PageSpec, PrefValue, PreferencesDraft, PreferencesModel, PreferencesState, PreferencesWindow, RowKind, RowSpec, SettingRule,
    SettingsDocument,
};
use craft_ui::runtime::overlay::Backdrop;
use craft_ui::testing::{Fixture, Frames, trial};
use egui::{Rect, Ui, Vec2, vec2};

struct Model;

impl PreferencesModel for Model {
    fn pages(&self) -> Vec<PageSpec<'_>> {
        ["General", "Type"].into_iter().map(|title| PageSpec::new(title, title, vec![RowSpec::new(title, title, RowKind::Bool(false))])).collect()
    }
    fn set(&mut self, _: &str, _: PrefValue) {}
    fn custom_row(&mut self, _: &mut Ui, _: &str) -> bool {
        false
    }
    fn custom_page(&mut self, _: &mut Ui, _: &str) -> bool {
        false
    }
    fn reset_page(&mut self, _: &str) {}
}

impl PreferencesDraft for Model {
    fn differs(&self) -> bool {
        false
    }
    fn apply(&mut self) -> Result<(), String> {
        Ok(())
    }
    fn cancel(&mut self) {}
}

/// The bounds of the window opened with `size`, or at its own size without it, in a room larger than either.
fn opened(size: Option<Vec2>) -> Rect {
    let mut state = PreferencesState::default();
    let mut fixture = Fixture::new(move |ui| {
        let mut window = PreferencesWindow::new(Bind::bound(&mut state)).embedded();
        if let Some(size) = size {
            window = window.size(size);
        }
        let _ = window.show(ui, &mut Model);
    });
    fixture.room(vec2(1600.0, 1200.0)).settle();
    fixture.by_role(Role::DIALOG).first().map(|dialog| dialog.rect).unwrap_or_else(|| panic!("the preferences window"))
}

#[trial]
fn the_window_opens_at_the_size_the_host_gives() {
    let own = opened(None);
    let asked = (own.size() + MIN_SIZE) / 2.0;
    let smaller = opened(Some(asked));
    assert!(smaller.width() < own.width() && smaller.height() < own.height(), "{smaller:?} is not smaller than {own:?}");
    let larger = opened(Some(own.size() + vec2(100.0, 100.0)));
    assert!(larger.width() > own.width() && larger.height() > own.height(), "{larger:?} is not larger than {own:?}");
}

#[trial]
fn a_size_that_is_not_finite_is_ignored() {
    let endless = opened(Some(vec2(f32::INFINITY, f32::NAN)));
    assert_eq!(endless.size(), opened(None).size(), "a size that is not finite opens the window at its own size");
}

/// Whether the window as a layer paints a scrim over the whole app room.
fn dims_the_app(backdrop: Option<Backdrop>) -> bool {
    let room = vec2(1600.0, 1200.0);
    let mut state = PreferencesState::default();
    let mut frames = Frames::new();
    frames.screen(room);
    let mut show = |ui: &mut Ui| {
        let mut window = PreferencesWindow::new(Bind::bound(&mut state)).embedded();
        if let Some(backdrop) = backdrop {
            window = window.backdrop(backdrop);
        }
        let _ = window.show(ui, &mut Model);
    };
    for _ in 0..30 {
        frames.frame(Vec::new(), &mut show);
    }
    frames
        .frame_shapes(&mut show)
        .iter()
        .any(|shape| matches!(shape, egui::Shape::Rect(rect) if rect.fill.a() > 0 && rect.rect.width() >= room.x && rect.rect.height() >= room.y))
}

#[trial]
fn the_window_dims_the_app_unless_the_host_asks_for_no_backdrop() {
    assert!(dims_the_app(None), "the default window paints a scrim over the app");
    assert!(dims_the_app(Some(Backdrop::Scrim)));
    assert!(!dims_the_app(Some(Backdrop::None)), "no backdrop paints no scrim");
}

#[trial]
fn mac_preferences_stays_above_the_editor_when_the_editor_is_pressed() {
    use craft_host::target::{Caps, Os, ShellInfo};
    use craft_ui::runtime::InstallSpec;
    use craft_ui::testing::windows::FakeSystem;
    use craft_ui_test_kit::windows::Windows;
    use egui::{Event, PointerButton, ViewportId, ViewportInfo, WindowLevel};
    use std::sync::Arc;

    let shell = ShellInfo::default().os(Os::Mac).caps(Caps::native(Os::Mac));
    let windows = Windows::with(InstallSpec::new(shell, Arc::new(FakeSystem::new())));
    let mut state = PreferencesState::default();
    let mut frame = |events| {
        windows.frame(events, vec![], |ui| {
            let _ = PreferencesWindow::new(Bind::bound(&mut state)).show(ui, &mut Model);
        })
    };
    windows.child_info(ViewportInfo { focused: Some(true), ..Default::default() });
    for _ in 0..4 {
        frame(vec![]);
    }
    let before = frame(vec![]);
    windows.child_info(ViewportInfo { focused: Some(false), ..Default::default() });
    windows.root_info(ViewportInfo { focused: Some(true), ..Default::default() });
    let pos = egui::pos2(5.0, 5.0);
    let press = Event::PointerButton { pos, button: PointerButton::Primary, pressed: true, modifiers: Default::default() };
    let clicked = frame(vec![Event::WindowFocused(true), Event::PointerMoved(pos), press]);
    for out in [before, clicked, frame(vec![])] {
        let (_, builder) = out.builders.iter().find(|(id, _)| *id != ViewportId::ROOT).expect("Preferences stays open");
        assert_eq!(builder.window_level, Some(WindowLevel::AlwaysOnTop));
        assert_eq!(builder.decorations, Some(true));
        assert_eq!((builder.minimize_button, builder.maximize_button), (Some(false), Some(false)));
    }
}

/// The width of a choice row's drop-down follows its rule, not its options; without one the same options make the
/// box wider (storytold/photocraft#26366).
#[trial]
fn a_choice_takes_the_width_its_rule_names() {
    #[derive(Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
    struct Page {
        short: String,
        long: String,
        plain: String,
    }
    #[derive(Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
    struct Prefs {
        general: Page,
    }
    let long = "an option with a name far too long for any drop-down of a preferences page to show it whole";
    let rule = |key: &str, label: &str| SettingRule::new(key).label(label).choices(&[("", label), ("other", long)]);
    let mut doc = SettingsDocument::new(Prefs::default()).expect("the settings serialize").rules(vec![
        SettingRule::new("general.short").label("Short").choices(&[("", "A")]).choice_width(LeastWidth::Points(250)),
        rule("general.long", "Long").choice_width(LeastWidth::Points(250)),
        rule("general.plain", "Plain"),
    ]);
    let mut state = PreferencesState::default();
    let mut fixture = Fixture::new(move |ui| {
        let _ = PreferencesWindow::new(Bind::bound(&mut state)).embedded().show(ui, &mut doc);
    });
    fixture.room(vec2(1600.0, 1200.0)).settle();
    let widths: Vec<f32> = fixture.by_role(Role::COMBO_BOX).iter().map(|select| select.rect.width()).collect();
    let [short, long, plain] = widths[..] else { panic!("three drop-downs: {widths:?}") };
    assert!((short - 250.0).abs() < 1.0 && (long - 250.0).abs() < 1.0, "both are as wide as their rule says: {widths:?}");
    assert!(plain > long + 1.0, "without a width the same options widen the box: {widths:?}");
}
