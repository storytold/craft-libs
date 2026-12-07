//! The token editor in Detail: pins, references and reset in the shown layer, a refused reference at its field, and a
//! read-only session.

use crate::fixtures::library_session;
use craft_behavior::MotionMode;
use craft_theme::edit::{self, Edit, Key, PinSlot, Value};
use craft_theme::{Appearance, ColorToken, Contrast, Mode, Rgba, Size, TextSize, ThemeId, builtins};
use craft_theme_editor::{Selection, SessionEdit, ThemePanel, ThemePanels, ThemeSession, ThemeWorkspace};
use craft_ui::contract::ShowContainer as _;
use craft_ui::layout_components::Row;
use craft_ui::testing::{Fixture, input, trial};
use egui::Vec2;
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

const TOKEN: ColorToken = ColorToken::SurfacePanel;
const OTHER: ColorToken = ColorToken::SurfaceRaised;

fn appearance(contrast: Contrast) -> Appearance {
    Appearance { mode: Mode::Dark, contrast, size: Size::Compact, text_size: TextSize::Small, reduced_motion: false }
}

/// The Detail panel over `session` with `TOKEN` picked; its edits go to the session as the host applies them.
struct Detail {
    fixture: Fixture,
    workspace: Rc<RefCell<ThemeWorkspace>>,
    theme: ThemeId,
}

impl Detail {
    fn new(session: ThemeSession, contrast: Contrast) -> Detail {
        let workspace = Rc::new(RefCell::new(ThemeWorkspace::new()));
        let theme = workspace.borrow_mut().sessions.open(session).id().clone();
        workspace.borrow_mut().selection.edit(|selection| selection.select(Selection::Role(TOKEN)));
        let (shown, id) = (Rc::clone(&workspace), theme.clone());
        let mut fixture = Fixture::new(move |ui| {
            let mut workspace = shown.borrow_mut();
            let mut panels = ThemePanels::new(&mut workspace, &id, appearance(contrast));
            Row::new().fill().show(ui, |ui, _| panels.show(ui, ThemePanel::Detail));
            let edits = panels.into_output().edits;
            workspace.apply(&id, edits);
        });
        fixture.room(Vec2::new(500.0, 900.0)).motion(MotionMode::Reduced).settle();
        Detail { fixture, workspace, theme }
    }

    /// The value at `key` in the open draft.
    fn read(&self, key: &Key) -> Option<Value> {
        let workspace = self.workspace.borrow();
        edit::read(workspace.sessions.get(&self.theme).expect("the session is open").shown(), key)
    }

    fn pin_key(slot: PinSlot) -> Key {
        Key::Pin(slot, Mode::Dark, TOKEN)
    }

    fn click(&mut self, label: &str) {
        let target = self.fixture.by_label(label).unwrap_or_else(|| panic!("`{label}` is shown"));
        self.fixture.click(&target);
    }

    /// Opens the pin popover and types `hex` into its hex field, committed with Enter.
    fn pin(&mut self, hex: &str) {
        self.click("Pin colour");
        self.click("Hex color");
        self.fixture
            .key(egui::Key::A, egui::Modifiers::COMMAND)
            .frame(vec![input::text(hex)])
            .key(egui::Key::Enter, egui::Modifiers::NONE)
            .frame(Vec::new());
    }

    fn shows(&self, text: &str) -> bool {
        self.fixture.texts().iter().any(|painted| painted.text.contains(text))
    }
}

#[trial]
fn a_pin_in_high_contrast_writes_the_high_contrast_slot_only() {
    let mut detail = Detail::new(library_session(), Contrast::High);
    detail.pin("336699");
    assert_eq!(
        detail
            .read(&Detail::pin_key(PinSlot::theme_high_contrast()))
            .map(|value| matches!(value, Value::Pin(entry) if entry.color == Some(Rgba::rgb(0x33, 0x66, 0x99)))),
        Some(true),
        "high_contrast.dark holds the pin"
    );
    assert_eq!(detail.read(&Detail::pin_key(PinSlot::theme())), None, "pins.dark is unchanged");
}

#[trial]
fn reset_removes_the_pin_and_the_value_is_the_derived_value_again() {
    let mut detail = Detail::new(library_session(), Contrast::Standard);
    let key = Detail::pin_key(PinSlot::theme());
    let pin = Edit::SetPin { slot: PinSlot::theme(), mode: Mode::Dark, token: TOKEN, color: Rgba::rgb(0x33, 0x66, 0x99) };
    detail.workspace.borrow_mut().apply(&detail.theme, vec![SessionEdit::set(pin, "Pin")]);
    detail.fixture.frame(Vec::new());
    assert!(detail.read(&key).is_some(), "the pin is set");
    detail.click("Reset to derived");
    assert_eq!(detail.read(&key), None, "the entry is gone");
}

#[trial]
fn a_reference_cycle_is_refused_at_the_field_and_the_draft_is_unchanged() {
    let mut detail = Detail::new(library_session(), Contrast::Standard);
    let theme = PinSlot::theme();
    // OTHER follows TOKEN; TOKEN following OTHER closes the cycle.
    let follow = SessionEdit::set(Edit::SetReference { slot: theme.clone(), mode: Mode::Dark, token: OTHER, target: TOKEN }, "Follow");
    detail.workspace.borrow_mut().apply(&detail.theme, vec![follow]);
    let before = detail.read(&Detail::pin_key(theme.clone()));
    detail.click("Follow another token");
    detail.click(OTHER.path());
    assert_eq!(detail.read(&Detail::pin_key(theme)), before, "the draft is unchanged");
    assert!(detail.workspace.borrow().sessions.get(&detail.theme).expect("the session is open").refused().is_some(), "the refusal is kept");
    detail.fixture.idle(2);
    assert!(detail.shows("cycle") || detail.shows("refer"), "the field says why");
}

#[trial]
fn a_builtin_session_sends_no_edits() {
    let mut detail = Detail::new(ThemeSession::builtin(Arc::new(builtins()[0].clone())), Contrast::Standard);
    assert!(detail.shows("read-only"), "the notice is shown");
    detail.click("Reset to derived");
    let before = detail.read(&Detail::pin_key(PinSlot::theme()));
    detail.click("Pin colour");
    assert_eq!(detail.read(&Detail::pin_key(PinSlot::theme())), before);
}

#[trial]
fn reset_after_a_green_neutral_seed_leaves_the_panel_derived_and_not_black() {
    let mut detail = Detail::new(library_session(), Contrast::Standard);
    let seed = Edit::SetSeed { seed: edit::Seed::Neutral, color: Rgba::rgb(0x2e, 0x8b, 0x57) };
    let pin = Edit::SetPin { slot: PinSlot::theme(), mode: Mode::Dark, token: TOKEN, color: Rgba::rgb(0x33, 0x66, 0x99) };
    detail.workspace.borrow_mut().apply(&detail.theme, vec![SessionEdit::set(seed, "Seed"), SessionEdit::set(pin, "Pin")]);
    detail.fixture.frame(Vec::new());
    detail.click("Reset to derived");
    detail.fixture.frame(Vec::new()).frame(Vec::new());
    assert_eq!(detail.read(&Detail::pin_key(PinSlot::theme())), None);
    let workspace = detail.workspace.borrow();
    let shown = workspace.sessions.get(&detail.theme).expect("open").shown();
    let explained = craft_theme::explain(shown, appearance(Contrast::Standard), None);
    for token in [TOKEN, OTHER, ColorToken::SurfaceBackground, ColorToken::SurfaceSunken] {
        let value = explained.color(token).expect("explained").value;
        assert!(value.to_oklch().l > 0.04, "{token:?} is {value:?}");
    }
}
