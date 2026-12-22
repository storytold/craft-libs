//! Submenus: a row opens its submenu as soon as the pointer is on it, in one pass that runs nothing outside the menu,
//! and an open submenu stays open while the pointer heads for it across other rows.

use craft_ui::buttons::Button;
use craft_ui::contract::{MemoProps, MemoView, Role, Show as _, ShowContainer as _, Trigger};
use craft_ui::menu::{Menu, MenuItem};
use craft_ui::testing::{Fixture, MemoRun, last_frame_memo_runs, pointer, trial};
use std::cell::Cell;
use std::rc::Rc;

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
fn a_submenu_remains_clickable_when_its_parent_fills_the_window_width() {
    let picked = Rc::new(Cell::new(false));
    let activate = picked.clone();
    let mut fixture = Fixture::new(move |ui| {
        let opener = Button::new("Open").show(ui);
        Menu::new("Parent menu").opened_by(&opener, Trigger::Click).show(ui, |ui, _| {
            MenuItem::new("A command label long enough to fill the window before the submenu opens").show(ui);
            Menu::submenu_row(ui, "Recent", |ui, _| {
                if MenuItem::new("Report.txt").show(ui).ran {
                    activate.set(true);
                }
            });
        });
    });
    let size = egui::vec2(190.0, 260.0);
    fixture.window(size).settle();
    let opener = fixture.by_label("Open").expect("the opener");
    fixture.click(&opener).settle();
    let recent = fixture.by_label("Recent").expect("the parent menu is open").center();
    fixture.frame(vec![pointer::moved(recent)]).idle(1);
    fixture.click_at(recent);
    assert!(!picked.get(), "clicking the opener must not run a submenu command");
    let report = fixture.by_label("Report.txt").expect("the submenu remains visible");
    let viewport = egui::Rect::from_min_size(egui::Pos2::ZERO, size);
    assert!(report.rect.width() > report.rect.height() && viewport.contains_rect(report.rect), "the item fits inside the window: {report:?}");
    fixture.click(&report).settle();
    assert!(picked.get(), "the submenu's visible item can be selected");
}

/// In a window too narrow for a submenu beside its menu, the submenu opens over the rows below its own. A pointer that
/// passes its row quickly and clicks a later row was aimed at that row, so no submenu command runs. Once the submenu
/// has been up long enough to see, a click in it runs its row, and a click on the submenu's own row lifts the wait.
#[trial]
fn a_quick_move_past_a_submenu_row_and_a_click_run_no_submenu_command() {
    for width in [190.0, 260.0] {
        for target in ["Save", "Export", "Quit"] {
            for (waits, asks) in [(false, false), (true, false), (false, true)] {
                let ran: Rc<Cell<Option<&str>>> = Rc::default();
                let run = Rc::clone(&ran);
                let mut fixture = Fixture::new(move |ui| {
                    let opener = Button::new("Open").show(ui);
                    Menu::new("Main").opened_by(&opener, Trigger::Click).show(ui, |ui, _| {
                        MenuItem::new("New document from a template").show(ui);
                        Menu::submenu_row(ui, "Recent", |ui, _| {
                            for name in ["Report.txt", "Notes.txt", "Plan.txt", "Budget.txt", "Draft.txt"] {
                                if MenuItem::new(name).show(ui).ran {
                                    run.set(Some(name));
                                }
                            }
                        });
                        for name in ["Save", "Export", "Quit"] {
                            MenuItem::new(name).show(ui);
                        }
                    });
                });
                fixture.window(egui::vec2(width, 400.0)).settle();
                let opener = fixture.by_label("Open").expect("the opener");
                fixture.click(&opener).settle();
                let recent = fixture.by_label("Recent").expect("the menu is open").center();
                let aim = fixture.by_label(target).expect("the row").center();
                fixture.frame(vec![pointer::moved(recent)]);
                if asks {
                    fixture.click_at(recent);
                }
                let mut at = recent;
                while at.y < aim.y {
                    at.y = (at.y + 24.0).min(aim.y);
                    fixture.frame(vec![pointer::moved(at)]);
                }
                let report = fixture.by_label("Report.txt").expect("the submenu opened");
                assert!(report.rect.x_range().contains(at.x), "{width}: the submenu lies over the menu: {report:?}");
                if waits {
                    fixture.advance(0.5).idle(1);
                }
                fixture.frame(vec![pointer::press(at)]).frame(vec![pointer::release(at)]).idle(1);
                assert_eq!(ran.get().is_some(), waits || asks, "{width}, {target}, waits {waits}, asks {asks}: {:?} ran", ran.get());
            }
        }
    }
}

#[trial]
fn a_tall_submenu_scrolls_within_its_vertical_fallback() {
    for opener_top in [0.0, 155.0] {
        let size = egui::vec2(190.0, 260.0);
        let (head, submenu) = tall_submenu_rects(size, opener_top);
        let viewport = egui::Rect::from_min_size(egui::Pos2::ZERO, size);
        assert!(viewport.contains_rect(submenu), "the submenu fits inside the window: {submenu:?}");
        assert!(submenu.bottom() <= head.top() || submenu.top() >= head.bottom(), "the submenu leaves the opener clear: {head:?}, {submenu:?}");
    }
}

#[trial]
fn a_tall_submenu_measures_its_full_height_when_it_fits_beside_the_opener() {
    let size = egui::vec2(900.0, 300.0);
    let (head, submenu) = tall_submenu_rects(size, 100.0);
    let vertical_room = head.top().max(size.y - head.bottom());
    assert!(submenu.left() >= head.right(), "the submenu fits beside the opener: {head:?}, {submenu:?}");
    assert!(submenu.height() > vertical_room, "a side-mounted submenu can use more height than a vertical fallback: {submenu:?}");
}

fn tall_submenu_rects(size: egui::Vec2, opener_top: f32) -> (egui::Rect, egui::Rect) {
    let mut fixture = Fixture::new(move |ui| {
        ui.add_space(opener_top);
        let opener = Button::new("Open").show(ui);
        Menu::new("Main").opened_by(&opener, Trigger::Click).show(ui, |ui, _| {
            MenuItem::new("A command label long enough to fill the window before the submenu opens").show(ui);
            Menu::submenu_row(ui, "Commands", |ui, _| {
                for i in 1..=16 {
                    MenuItem::new(format!("Command {i}")).show(ui);
                }
            });
        });
    });
    fixture.window(size).settle();
    let opener = fixture.by_label("Open").expect("the opener");
    fixture.click(&opener).settle();
    let head = fixture.by_label("Commands").expect("the submenu opener").rect;
    fixture.frame(vec![pointer::moved(head.center())]).idle(1);
    let menus = fixture.by_role(Role::MENU);
    assert_eq!(menus.len(), 2, "both menu levels remain open");
    let submenu = menus.last().expect("the submenu is shown").rect;
    (head, submenu)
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
