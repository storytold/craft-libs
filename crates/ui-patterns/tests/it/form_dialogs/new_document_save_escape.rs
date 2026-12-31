use craft_ui::contract::Bind;
use craft_ui::patterns::form_dialogs::{DocumentOptions, NewDocumentDialog};
use craft_ui::patterns::presets::{GroupPath, PresetLibrary};
use craft_ui::runtime::overlay::CloseReason;
use craft_ui::testing::{Fixture, trial};
use egui::{Key, Modifiers, Vec2};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// Escape in the preset name goes back to the details and saves nothing; the next Escape closes the dialog.
#[trial]
fn escape_drops_only_the_name_then_the_next_escape_closes() {
    leave_the_pane(true, |fixture| {
        fixture.key(Key::Escape, Modifiers::NONE);
    });
}

/// Escape returns to the details from the untouched preset name or either pane button.
#[trial]
fn escape_leaves_the_pane_from_its_own_controls() {
    for button in [None, Some("Save Preset"), Some("Cancel")] {
        leave_the_pane(button.is_some(), |fixture| {
            if let Some(button) = button {
                tab_to_button(fixture, button);
            }
            fixture.key(Key::Escape, Modifiers::NONE);
        });
    }
}

#[trial]
fn escape_clears_a_duplicate_preset_name_refusal() {
    let shows_refusal = |fixture: &Fixture| fixture.texts().iter().any(|text| text.text == "A preset with this name already exists.");
    leave_the_pane(false, |fixture| {
        assert!(!shows_refusal(fixture), "opening the pane shows no refusal");
        fixture.type_text("Saved 1").idle(4);
        fixture.key(Key::Enter, Modifiers::NONE).idle(10);
        assert!(shows_refusal(fixture), "submitting a duplicate shows the refusal");
        fixture.key(Key::Escape, Modifiers::NONE);
    });
}

/// Escape on Create closes the dialog while the Save Document Preset pane is open.
#[trial]
fn escape_on_create_closes_the_dialog_with_the_save_pane_open() {
    let closed = Rc::new(Cell::new(None));
    let done = closed.clone();
    let mut options = DocumentOptions::default();
    let mut fixture = Fixture::new(move |ui| {
        let shown = NewDocumentDialog::new(Bind::bound(&mut options)).show(ui);
        if let Some(reason) = shown.closed {
            done.set(Some(reason));
        }
    });
    fixture.room(Vec2::new(1400.0, 1000.0)).idle(30);
    let icon = fixture.by_label("Save Document Preset").unwrap();
    fixture.click(&icon).idle(10);
    assert!(fixture.by_label("Preset Name").is_some());
    tab_to_button(&mut fixture, "Create");
    fixture.key(Key::Escape, Modifiers::NONE).idle(10);
    assert_eq!(closed.get(), Some(CloseReason::Escape));
}

/// Cancel returns focus to the save icon by keyboard and by pointer.
#[trial]
fn cancel_returns_focus_to_the_save_icon() {
    leave_the_pane(true, |fixture| {
        tab_to_button(fixture, "Cancel");
        fixture.key(Key::Space, Modifiers::NONE);
    });
    leave_the_pane(true, |fixture| {
        let cancel = fixture.by_label("Cancel").expect("the pane has Cancel");
        fixture.click(&cancel);
    });
}

/// Opens the Save Document Preset pane twice and runs `leave` after typing a name if `typed` is true.
/// Escape then closes the dialog from the details.
fn leave_the_pane(typed: bool, leave: impl Fn(&mut Fixture)) {
    let mut presets = PresetLibrary::new();
    presets.add(&GroupPath::root(), "Saved 1", DocumentOptions::default()).unwrap();
    let library = Rc::new(RefCell::new(presets));
    let closed = Rc::new(Cell::new(false));
    let (saved, done) = (library.clone(), closed.clone());
    let mut options = DocumentOptions::default();
    let mut fixture = Fixture::new(move |ui| {
        let mut bound = saved.borrow().clone();
        let shown = NewDocumentDialog::new(Bind::bound(&mut options)).saved(Bind::bound(&mut bound)).show(ui);
        done.set(done.get() || shown.closed.is_some());
        *saved.borrow_mut() = bound;
    });
    fixture.room(Vec2::new(1400.0, 1000.0)).idle(30);
    fixture.type_text("Untouched").idle(4);
    for _ in 0..2 {
        let icon = fixture.by_label("Save Document Preset").unwrap();
        fixture.click(&icon).idle(10);
        assert!(fixture.by_label("Preset Name").is_some());
        assert!(fixture.texts().iter().any(|text| text.text == "Saved 2"));
        if typed {
            fixture.type_text("Discarded").idle(4);
            assert!(fixture.texts().iter().any(|text| text.text == "Discarded"));
        }
        leave(&mut fixture);
        fixture.idle(10);
        assert!(!closed.get());
        assert!(fixture.by_label("Preset Name").is_none());
        assert!(fixture.texts().iter().any(|text| text.text == "Untouched"));
        assert_eq!(library.borrow().items().len(), 1);
        assert_eq!(fixture.platform_tree().focused_key(), fixture.by_label("Save Document Preset").unwrap().node);
    }
    fixture.key(Key::Escape, Modifiers::NONE).idle(4);
    assert!(closed.get());
}

fn tab_to_button(fixture: &mut Fixture, button: &str) {
    let focused = |fixture: &Fixture| fixture.platform_tree().focused_key() == fixture.by_label(button).unwrap().node;
    for _ in 0..8 {
        if focused(fixture) {
            break;
        }
        fixture.key(Key::Tab, Modifiers::NONE).idle(4);
    }
    assert!(focused(fixture), "Tab reaches {button}");
}
