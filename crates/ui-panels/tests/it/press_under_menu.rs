//! `Dialog::takes_press_under_menu`: one click on a modeless dialog's button closes a menu opened elsewhere and picks
//! the button. Every other press beside an open menu only closes the menu.

use std::cell::Cell;
use std::rc::Rc;

use craft_ui::buttons::Button;
use craft_ui::contract::overlay::Trigger;
use craft_ui::contract::{Bind, Show as _, ShowContainer as _};
use craft_ui::dialog::Dialog;
use craft_ui::menu::{Menu, MenuItem};
use craft_ui::sections::{DialogRole, FooterButton};
use craft_ui::testing::{Fixture, trial};
use egui::{Pos2, Rect, Ui, Vec2};

const WINDOW: Vec2 = Vec2::new(800.0, 600.0);
const MENU: &str = "Edit";
const INSIDE_MENU: &str = "Sort";
const ROW: &str = "Undo";
const CANVAS: &str = "Canvas";
const LATER: &str = "Later";

/// The dialog's state and what the presses reached.
struct Seen {
    open: Cell<bool>,
    canvas_clicks: Cell<u32>,
    row_picks: Cell<u32>,
    /// Where the menu's opener stands.
    menu_at: Cell<Pos2>,
}

fn menu(ui: &mut Ui, name: &'static str, seen: &Seen) {
    let opener = Button::new(name).show(ui);
    Menu::new(format!("{name} menu")).opened_by(&opener, Trigger::Click).show(ui, |ui, _| {
        if MenuItem::new(format!("{ROW} {name}")).show(ui).ran {
            seen.row_picks.set(seen.row_picks.get() + 1);
        }
    });
}

/// A window with a menu, a canvas button and a modeless dialog that `takes_press` or not.
fn window(takes_press: bool) -> (Fixture, Rc<Seen>) {
    let seen =
        Rc::new(Seen { open: Cell::new(true), canvas_clicks: Cell::new(0), row_picks: Cell::new(0), menu_at: Cell::new(Pos2::new(10.0, 10.0)) });
    let shown = Rc::clone(&seen);
    let mut fixture = Fixture::new(move |ui| {
        let at = |at: Pos2| egui::UiBuilder::new().max_rect(Rect::from_min_size(at, Vec2::new(200.0, 40.0)));
        ui.scope_builder(at(shown.menu_at.get()), |ui| menu(ui, MENU, &shown));
        ui.scope_builder(at(Pos2::new(10.0, 550.0)), |ui| {
            if Button::new(CANVAS).show(ui).clicked() {
                shown.canvas_clicks.set(shown.canvas_clicks.get() + 1);
            }
        });

        let mut open = shown.open.get();
        Dialog::new("Autosave copies")
            .opened(Bind::bound(&mut open))
            .buttons([FooterButton::new(LATER, DialogRole::Cancel)])
            .modeless()
            .takes_press_under_menu(takes_press)
            .show(ui, |ui, _| menu(ui, INSIDE_MENU, &shown));
        shown.open.set(open);
    });
    fixture.window(WINDOW).settle();
    (fixture, seen)
}

fn click(fixture: &mut Fixture, label: &str) {
    let target = fixture.by_label(label).unwrap_or_else(|| panic!("{label} shows"));
    fixture.click(&target).settle();
}

fn menu_open(fixture: &Fixture, name: &str) -> bool {
    fixture.by_label(&format!("{ROW} {name}")).is_some()
}

#[trial]
fn one_click_on_the_dialogs_button_closes_the_menu_and_picks_it() {
    for takes_press in [false, true] {
        let (mut fixture, seen) = window(takes_press);
        click(&mut fixture, MENU);
        assert!(menu_open(&fixture, MENU));

        click(&mut fixture, LATER);
        assert!(!menu_open(&fixture, MENU), "the click closes the menu");
        assert_eq!(seen.open.get(), !takes_press, "and reaches the dialog only when it asks for it");
    }
}

#[trial]
fn a_press_beside_the_dialog_still_only_closes_the_menu() {
    let (mut fixture, seen) = window(true);
    click(&mut fixture, MENU);
    click(&mut fixture, CANVAS);
    assert!(!menu_open(&fixture, MENU));
    assert_eq!(seen.canvas_clicks.get(), 0, "the canvas gets no click from the press that closed the menu");
    assert!(seen.open.get());
}

#[trial]
fn a_menu_opened_from_inside_the_dialog_takes_its_press() {
    let (mut fixture, seen) = window(true);
    click(&mut fixture, INSIDE_MENU);
    assert!(menu_open(&fixture, INSIDE_MENU));

    click(&mut fixture, LATER);
    assert!(!menu_open(&fixture, INSIDE_MENU));
    assert!(seen.open.get(), "the press beside the dialog's own menu only closes that menu");
}

#[trial]
fn a_menu_row_over_the_dialog_stays_the_menus() {
    let (mut fixture, seen) = window(true);
    // The menu's first row lands on the dialog's button
    let later = fixture.by_label(LATER).expect("the dialog's button shows").rect;
    seen.menu_at.set(Pos2::new(later.left(), later.top() - 40.0));
    fixture.settle();
    let opener = fixture.by_label(MENU).expect("the opener shows");
    fixture.access(craft_ui::testing::focus::AccessActionKind::Click, &opener).settle();
    let row = fixture.by_label(&format!("{ROW} {MENU}")).expect("the menu is open");
    assert!(row.rect.intersects(later), "the row covers the button: {:?} {later:?}", row.rect);

    fixture.click_at(row.rect.intersect(later).center()).settle();
    assert_eq!(seen.row_picks.get(), 1, "the row is picked");
    assert!(seen.open.get(), "the button under it is not");
}
