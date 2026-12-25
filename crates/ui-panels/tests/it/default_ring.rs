//! The default ring (`line.default_edge`): a theme that sets it (Classic) rings the button Enter presses now, and only
//! that one: a focused push button, else the dialog's default button while the focused part leaves Enter to it.

use craft_theme::{Contrast, Mode, ThemeId, Variant};
use craft_ui::buttons::Button;
use craft_ui::contract::{Bind, Props as _, Show as _, ShowContainer as _};
use craft_ui::dialog::{CloseScope, Dialog, DialogHost, HostedUnsavedChangesDialog, UnsavedChangesDialog};
use craft_ui::sections::{DialogRole, FooterButton};
use craft_ui::testing::{Fixture, trial};
use craft_ui::text::TextField;
use egui::{Color32, Key, Modifiers, Shape};
use std::cell::RefCell;
use std::rc::Rc;

const BUTTONS: [&str; 4] = ["Join us", "Cancel", "OK", "Revert"];

/// A Classic dialog with a Name field and a primary body button over Cancel and OK, which Enter answers when `enter`.
/// The field has the focus first.
fn dialog(enter: bool) -> Fixture {
    let mut fixture = Fixture::new(move |ui| {
        let (mut open, mut name) = (true, String::new());
        let _ = Dialog::new("About")
            .opened(Bind::bound(&mut open))
            .close_on_enter(enter)
            .buttons([FooterButton::new("Cancel", DialogRole::Cancel), FooterButton::new("OK", DialogRole::Accept)])
            .show(ui, |ui, _| {
                TextField::new("Name", Bind::bound(&mut name)).show(ui);
                let _ = Button::new("Join us").variant(Variant::PRIMARY).show(ui);
            });
    });
    classic(&mut fixture);
    fixture
}

fn classic(fixture: &mut Fixture) {
    fixture.theme_id(ThemeId::parse("craft.classic").expect("a theme id")).theme(Mode::Light, Contrast::Standard).pixels_per_point(1.0);
    fixture.idle(30);
}

/// The buttons a black ring frames: one lying within a pixel of the button's edges.
fn ringed(fixture: &mut Fixture) -> Vec<&'static str> {
    let rings: Vec<egui::Rect> = fixture
        .frame_shapes()
        .into_iter()
        .filter_map(|shape| match shape {
            Shape::Rect(rect) if rect.stroke.color == Color32::BLACK && rect.stroke.width > 0.0 => Some(rect.rect),
            _ => None,
        })
        .collect();
    BUTTONS
        .into_iter()
        .filter(|label| {
            fixture.by_label(label).is_some_and(|button| {
                rings.iter().any(|ring| button.rect.expand(1.0).contains_rect(*ring) && ring.contains_rect(button.rect.shrink(1.0)))
            })
        })
        .collect()
}

/// Moves the focus to `label` with Tab.
fn tab_to(fixture: &mut Fixture, label: &str) {
    let node = fixture.by_label(label).unwrap_or_else(|| panic!("{label} is shown")).node;
    for _ in 0..8 {
        if fixture.tree().focused_key() == node {
            return;
        }
        fixture.key(Key::Tab, Modifiers::NONE).idle(2);
    }
    panic!("Tab reaches {label}");
}

#[trial]
fn classic_rings_the_button_enter_presses() {
    let mut fixture = dialog(true);
    let field = fixture.by_label("Name").expect("the Name field").node;
    assert_eq!(fixture.tree().focused_key(), field, "the field has the focus first");
    assert_eq!(ringed(&mut fixture), ["OK"], "a field leaves Enter to OK");
    tab_to(&mut fixture, "Cancel");
    assert_eq!(ringed(&mut fixture), ["Cancel"], "a focused Cancel takes Enter and the ring");
    tab_to(&mut fixture, "Join us");
    assert_eq!(ringed(&mut fixture), ["Join us"], "a focused body button takes Enter and the ring");

    let mut fixture = dialog(false);
    assert!(ringed(&mut fixture).is_empty(), "with Enter answering no button and a field focused, nothing is ringed");
    tab_to(&mut fixture, "OK");
    assert_eq!(ringed(&mut fixture), ["OK"], "a focused OK takes Enter itself");
}

/// The revert question holds Enter from every button, so its focused Cancel shows no ring.
#[trial]
fn classic_rings_nothing_where_enter_presses_nothing() {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    host.borrow_mut().open(HostedUnsavedChangesDialog::new(UnsavedChangesDialog::new(CloseScope::Revert, "poster.psd")));
    let shown = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
    classic(&mut fixture);
    let cancel = fixture.by_label("Cancel").expect("Cancel shows").node;
    assert_eq!(fixture.tree().focused_key(), cancel, "Cancel has the focus first");
    let rings = ringed(&mut fixture);
    assert!(rings.is_empty(), "no button is ringed: {rings:?}");
}
