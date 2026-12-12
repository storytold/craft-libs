//! Submenus: a row opens its submenu as soon as the pointer is on it, in one pass that runs nothing outside the menu,
//! and an open submenu stays open while the pointer heads for it across other rows.

use craft_ui::buttons::Button;
use craft_ui::contract::{Entry, MemoProps, MemoView, PopupKind, Role, Show as _, ShowContainer as _, Trigger};
use craft_ui::menu::{GroupItem, Menu, MenuItem, PanelMenu, PanelRow};
use craft_ui::testing::{Fixture, MemoRun, last_frame_memo_runs, pointer, trial};

#[trial]
fn a_disabled_panel_submenu_keeps_its_popup_semantics_without_opening() {
    let mut fixture = Fixture::new(|ui| {
        let opener = Button::new("Open").show(ui);
        Menu::new("Panel").opened_by(&opener, Trigger::Click).show(ui, |ui, _| {
            PanelMenu::new(
                vec![
                    PanelRow::DisabledSubmenu("Unavailable".into()),
                    PanelRow::Submenu("Available".into(), vec![PanelRow::Item(Entry::new(GroupItem::ClosePanel, "Close"))]),
                ],
                Vec::new(),
            )
            .show(ui);
        });
    });
    fixture.settle();
    let opener = fixture.by_label("Open").expect("the panel menu opener");
    fixture.click(&opener).settle();

    let unavailable = fixture.by_label("Unavailable").expect("the disabled submenu");
    assert!(fixture.tree().is_disabled_key(unavailable.node));
    assert_eq!(fixture.tree().has_popup_of(unavailable.node), Some(PopupKind::Menu));
    let open_menus = fixture.by_role(Role::MENU).len();
    fixture.click(&unavailable).settle();
    assert_eq!(fixture.by_role(Role::MENU).len(), open_menus, "the disabled row opens no submenu");
    assert!(fixture.by_label("Unavailable").is_some(), "the parent menu stays open");

    let available = fixture.by_label("Available").expect("the enabled submenu");
    fixture.frame(vec![pointer::moved(available.center())]).idle(1);
    assert!(fixture.by_label("Close").is_some(), "an enabled panel submenu still opens");
}

#[trial]
fn disabling_an_open_panel_submenu_releases_its_siblings_aim() {
    use std::cell::Cell;
    use std::rc::Rc;

    let unavailable = Rc::new(Cell::new(false));
    let disabled = Rc::clone(&unavailable);
    let mut fixture = Fixture::new(move |ui| {
        let opener = Button::new("Open").show(ui);
        Menu::new("Panel").opened_by(&opener, Trigger::Click).show(ui, |ui, _| {
            let recent = if disabled.get() {
                PanelRow::DisabledSubmenu("Recent".into())
            } else {
                let files = ["Report.txt", "Notes.txt", "Plan.txt", "Budget.txt", "Draft.txt"];
                let rows = files.into_iter().enumerate().map(|(index, file)| PanelRow::Item(Entry::new(GroupItem::MoveTo(index), file))).collect();
                PanelRow::Submenu("Recent".into(), rows)
            };
            let templates = PanelRow::Submenu("Templates".into(), vec![PanelRow::Item(Entry::new(GroupItem::ClosePanel, "Blank"))]);
            PanelMenu::new(vec![recent, templates], Vec::new()).show(ui);
        });
    });
    fixture.settle();
    let opener = fixture.by_label("Open").expect("the panel menu opener");
    fixture.click(&opener).settle();
    let recent = fixture.by_label("Recent").expect("the first submenu row").center();
    fixture.frame(vec![pointer::moved(recent)]).idle(1);
    assert!(fixture.by_label("Report.txt").is_some(), "the first submenu is open");
    let draft = fixture.by_label("Draft.txt").expect("the first submenu's last row").rect;
    let templates = fixture.by_label("Templates").expect("the sibling submenu row").rect;
    let crossing = egui::pos2(templates.max.x - 2.0, templates.center().y);
    assert!(crossing.y < draft.max.y, "the old submenu reaches below the crossing point");

    unavailable.set(true);
    fixture.frame(vec![pointer::moved(crossing)]).idle(1);
    assert!(fixture.by_label("Report.txt").is_none(), "the disabled row's submenu closes");
    assert!(fixture.by_label("Blank").is_some(), "the sibling opens without waiting on the disabled row's aim");
}

/// A menu with two submenu rows, Recent and Templates, the first with a submenu taller than the rows below it.
fn open_menu() -> Fixture {
    let mut fixture = Fixture::new(|ui| {
        let opener = Button::new("Open").show(ui);
        Menu::new("Main").opened_by(&opener, Trigger::Click).show(ui, |ui, _| {
            MenuItem::new("New").show(ui);
            Menu::submenu_row(ui, "Recent", |ui, _| {
                for name in ["Report.txt", "Notes.txt", "Plan.txt", "Budget.txt", "Draft.txt"] {
                    MenuItem::new(name).show(ui);
                }
            });
            Menu::submenu_row(ui, "Templates", |ui, _| {
                MenuItem::new("Blank").show(ui);
            });
        });
    });
    fixture.settle();
    let opener = fixture.by_label("Open").expect("the opener");
    fixture.click(&opener);
    fixture.settle();
    fixture
}

#[trial]
fn a_submenu_opens_as_soon_as_the_pointer_is_on_its_row() {
    let mut fixture = open_menu();
    let recent = fixture.by_label("Recent").expect("the menu is open").center();
    fixture.frame(vec![pointer::moved(recent)]).idle(1);
    assert!(fixture.by_label("Report.txt").is_some(), "the submenu opens without the pointer resting on its row");
}

#[trial]
fn an_open_submenu_stays_open_while_the_pointer_heads_for_it_across_another_row() {
    let mut fixture = open_menu();
    let recent = fixture.by_label("Recent").expect("the menu is open").center();
    fixture.frame(vec![pointer::moved(recent)]).idle(1);
    let first = fixture.by_label("Report.txt").expect("the submenu is open").rect;
    let submenu = first.union(fixture.by_label("Draft.txt").expect("the submenu's last row").rect);
    let templates = fixture.by_label("Templates").expect("the second submenu row").rect;
    // A point on Templates, near the submenu's edge and level with its rows: the pointer heads for the submenu.
    let crossing = egui::pos2(templates.max.x - 2.0, templates.center().y);
    assert!(crossing.y < submenu.max.y, "the submenu reaches below the crossing point");
    fixture.frame(vec![pointer::moved(crossing)]);
    // The rest asks one wake at its end, not a pass in every frame: the frames that follow at once (row hover) end
    // before it.
    let mut frames = 0;
    while fixture.next_frame_asked() && frames < 60 {
        fixture.frame(vec![]);
        frames += 1;
    }
    assert!(fixture.by_label("Report.txt").is_some(), "the submenu the pointer heads for stays open");
    assert!(fixture.by_label("Blank").is_none(), "the crossed row does not open its submenu while it waits ({frames} frames)");
    assert!(fixture.repaint_delay().is_some() && !fixture.next_frame_asked(), "the rest waits for a wake");
    fixture.advance(0.4).idle(2);
    assert!(fixture.by_label("Blank").is_some(), "the crossed row takes over once the pointer rests on it");
}

/// A menu closed with its submenu open opens again with no submenu open: the level drops the submenu it left open.
#[trial]
fn a_reopened_menu_shows_no_submenu_left_open_when_it_closed() {
    let mut fixture = open_menu();
    let recent = fixture.by_label("Recent").expect("the menu is open").center();
    fixture.frame(vec![pointer::moved(recent)]).idle(1);
    assert!(fixture.by_label("Report.txt").is_some(), "premise: the submenu is open");
    // A click away from the menu closes it, submenu and all, and leaves the pointer off its rows.
    // Just past the opener's end, on its line: the menu hangs below the opener.
    let away = fixture.by_label("Open").expect("the opener").rect.right_center() + egui::vec2(8.0, 0.0);
    fixture.click_at(away);
    fixture.settle();
    assert!(fixture.by_label("Recent").is_none(), "premise: the menu closed");
    let opener = fixture.by_label("Open").expect("the opener");
    fixture.click(&opener);
    fixture.settle();
    assert!(fixture.by_label("Recent").is_some(), "premise: the menu opened again");
    assert!(fixture.by_label("Report.txt").is_none(), "the reopened menu shows no submenu");
}

/// Escape closes a submenu the pointer opened, and the row the pointer still rests on does not open it again, so a
/// second Escape closes the menu.
#[trial]
fn escape_closes_a_menu_whose_submenu_the_pointer_opened() {
    let mut fixture = open_menu();
    let recent = fixture.by_label("Recent").expect("the menu is open").center();
    fixture.frame(vec![pointer::moved(recent)]).idle(1);
    assert!(fixture.by_label("Report.txt").is_some(), "premise: the submenu is open");
    fixture.key(egui::Key::Escape, egui::Modifiers::NONE).settle();
    assert!(fixture.by_label("Report.txt").is_none(), "the first Escape closes the submenu");
    fixture.key(egui::Key::Escape, egui::Modifiers::NONE).settle();
    assert!(fixture.by_label("Recent").is_none(), "the second Escape closes the menu");
}

/// The filled rects a frame painted over most of `row`: a lit row's highlight.
fn fills_in(shapes: &[egui::Shape], row: egui::Rect) -> usize {
    shapes
        .iter()
        .filter(|shape| match shape {
            egui::Shape::Rect(rect) => rect.fill.a() > 0 && row.expand(0.5).contains_rect(rect.rect) && rect.rect.height() > row.height() / 2.0,
            _ => false,
        })
        .count()
}

/// A view beside the menu: a status button.
#[derive(MemoProps)]
struct Status {}

fn status(_: &mut Status, ui: &mut egui::Ui) {
    Button::new("Status").show(ui);
}

/// The runs of the status view in the last frame.
fn status_runs(fixture: &Fixture) -> usize {
    last_frame_memo_runs(fixture.ctx()).iter().filter(|(name, _, run)| name.ends_with("Status") && *run == MemoRun::Ran).count()
}

/// Opening a submenu changes only the menu: the frame that moves the pointer onto its row runs one pass that lights the
/// row and shows the submenu, and a memoized view beside the menu runs in none of the frames until the menu rests.
#[trial]
fn opening_a_submenu_runs_one_pass_and_nothing_outside_the_menu() {
    let mut fixture = Fixture::new(|ui| {
        MemoView::new("status", Status {}, status).show(ui);
        let opener = Button::new("Open").show(ui);
        Menu::new("Main").opened_by(&opener, Trigger::Click).show(ui, |ui, _| {
            MenuItem::new("New").show(ui);
            Menu::submenu_row(ui, "Recent", |ui, _| {
                for name in ["Report.txt", "Notes.txt", "Plan.txt"] {
                    MenuItem::new(name).show(ui);
                }
            });
            MenuItem::new("Quit").show(ui);
        });
    });
    fixture.settle();
    let opener = fixture.by_label("Open").expect("the opener");
    fixture.click(&opener).settle().idle(2);
    let recent = fixture.by_label("Recent").expect("the menu is open").rect;
    assert_eq!(fills_in(&fixture.frame_shapes(), recent), 0, "Recent is not lit before the pointer reaches it");

    let shapes = fixture.frame_shapes_with(vec![pointer::moved(recent.center())]);
    let opening = fixture.passes();
    let mut runs = status_runs(&fixture);
    assert!(fills_in(&shapes, recent) > 0, "Recent is lit in the frame the pointer reaches it");
    assert!(fixture.by_label("Report.txt").is_some(), "the submenu shows in that frame");
    let mut follow_ups = Vec::new();
    while fixture.repaint_requested() && follow_ups.len() < 30 {
        fixture.frame(vec![]);
        follow_ups.push(fixture.passes());
        runs += status_runs(&fixture);
    }
    let counts = format!("passes {opening}, follow-up frames' passes {follow_ups:?}, status view runs {runs}");
    assert_eq!(opening, 1, "the frame that opens the submenu runs one pass: {counts}");
    assert!(follow_ups.iter().all(|&passes| passes == 1), "every follow-up frame runs one pass: {counts}");
    assert!(!fixture.repaint_requested(), "the menu rests: {counts}");
    assert_eq!(runs, 0, "the memoized view beside the menu runs while the submenu opens: {counts}");
}
