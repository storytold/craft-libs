//! Submenus: a row opens its submenu as soon as the pointer is on it, in one pass that runs nothing outside the menu,
//! and an open submenu stays open while the pointer heads for it across other rows.

use craft_behavior::Selection;
use craft_theme::Srgba;
use craft_ui::buttons::Button;
use craft_ui::choice::SwatchTable;
use craft_ui::contract::{ActivateOn, Bind, MemoProps, MemoView, Role, Show as _, ShowContainer as _, Trigger};
use craft_ui::menu::{Menu, MenuItem};
use craft_ui::runtime::env::Label;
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

/// One press on the opener, dragged with the button held, reaches every level (storytold/photocraft#27029): a submenu
/// row opens its submenu and lights, the next row closes it, a greyed one opens nothing, and only a release over an
/// item runs one.
#[trial]
fn a_held_press_opens_submenus_and_runs_the_item_it_is_released_on() {
    let ran = Rc::new(Cell::new(0));
    let runs = ran.clone();
    let mut fixture = Fixture::new(move |ui| {
        let opener = Button::new("Open").show(ui);
        Menu::new("Main").opened_by(&opener, Trigger::Press).show(ui, |ui, _| {
            MenuItem::new("New").show(ui);
            Menu::submenu_row(ui, "Recent", |ui, _| {
                MenuItem::new("Report.txt").show(ui);
                Menu::submenu_row(ui, "Older", |ui, _| {
                    if MenuItem::new("Notes.txt").show(ui).ran {
                        runs.set(runs.get() + 1);
                    }
                });
            });
            Menu::submenu_row_enabled(ui, "Greyed", false, |ui, _| {
                MenuItem::new("Never").show(ui);
            });
        });
    });
    fixture.settle();
    let opener = fixture.by_label("Open").expect("the opener");
    fixture.press(&opener).idle(2);
    let drag = |fixture: &mut Fixture, label: &str| {
        let to = fixture.by_label(label).unwrap_or_else(|| panic!("{label} is shown")).center();
        fixture.frame(vec![pointer::moved(to)]).idle(30);
        to
    };
    drag(&mut fixture, "Recent");
    assert!(fixture.by_label("Report.txt").is_some(), "the held press opens the submenu");
    for other in ["Greyed", "New"] {
        drag(&mut fixture, "Recent");
        drag(&mut fixture, other);
        assert!(fixture.by_label("Report.txt").is_none(), "{other} closes the submenu");
        assert!(fixture.by_label("Never").is_none(), "a greyed row opens nothing");
    }
    drag(&mut fixture, "Recent");
    drag(&mut fixture, "Older");
    let notes = drag(&mut fixture, "Notes.txt");
    fixture.release_at(notes).settle();
    assert_eq!(ran.get(), 1, "the release runs the item once");
    assert!(fixture.by_label("Recent").is_none(), "and closes every menu");

    fixture.press(&opener).idle(2);
    let recent = drag(&mut fixture, "Recent");
    fixture.release_at(recent).settle();
    assert!(fixture.by_label("Report.txt").is_some(), "a release on a submenu row leaves its submenu open");
    assert_eq!(ran.get(), 1);
}

/// The two disclosure actions are distinct from clicking a row, which always opens it.
#[trial]
fn access_can_open_a_submenu_and_close_it_from_one_of_its_commands() {
    use craft_ui::testing::focus::AccessActionKind;
    let mut fixture = open_menu();
    let recent = fixture.by_label("Recent").expect("the submenu row");
    assert_eq!(fixture.tree().expanded_of(recent.node), Some(false));
    fixture.access(AccessActionKind::Expand, &recent).settle();
    assert_eq!(fixture.tree().expanded_of(recent.node), Some(true));
    let command = fixture.by_label("Report.txt").expect("the submenu opened");
    fixture.access(AccessActionKind::Focus, &command).settle();
    assert_eq!(fixture.tree().focused_key(), command.node);
    fixture.access(AccessActionKind::Collapse, &recent).settle();
    assert!(fixture.by_label("Report.txt").is_none());
    assert_eq!(fixture.tree().expanded_of(recent.node), Some(false));
    assert_eq!(fixture.tree().focused_key(), recent.node);
}

/// A click on a submenu's row opens its submenu and leaves it open, as production's menus did: a pointer click after the
/// pointer already opened it, and a script's click with no pointer over the menu. Guards against a click that toggled
/// the submenu the hover had opened shut again, so a script never reached its rows (LoopCraft journeys 2 and 18).
#[trial]
fn a_click_on_a_submenu_row_leaves_its_submenu_open() {
    use craft_ui::testing::focus::AccessActionKind;
    for by_script in [false, true] {
        let mut fixture = open_menu();
        let recent = fixture.by_label("Recent").expect("the menu is open");
        if by_script {
            fixture.access(AccessActionKind::Click, &recent).settle();
        } else {
            fixture.frame(vec![pointer::moved(recent.center())]).idle(1);
            fixture.click(&recent).settle();
        }
        assert!(fixture.by_label("Report.txt").is_some(), "the submenu is open after the click (script: {by_script})");
    }
}

/// A script's click on a submenu row while the keyboard holds the focus on another row (a menu opened by key focuses its
/// first row) opens the submenu and keeps it open in the frames after: the row becomes the level's active row and
/// takes the focus, as a pointer resting on it does. Guards against a submenu that the focused first row's lead shut
/// on the next frame (LoopCraft journeys 2 and 18).
#[trial]
fn a_script_click_on_a_later_submenu_row_keeps_its_submenu_open_with_focus_on_the_first_row() {
    use craft_host::target::Os;
    use craft_ui::menu::bar::{MenuBar, MenuTitle};
    use craft_ui::testing::focus::AccessActionKind;
    use egui::{Key, Modifiers};
    let first = Rc::new(Cell::new(None));
    let shown = first.clone();
    let mut fixture = Fixture::new(move |ui| {
        let shown = shown.clone();
        let titles = vec![MenuTitle::new("&File", move |ui| {
            shown.set(Some(MenuItem::new("New").show(ui).response.id));
            Menu::submenu_row(ui, "Recent", |ui, _| {
                MenuItem::new("Report.txt").show(ui);
            });
        })];
        MenuBar::new("Main menu", titles).show(ui);
    });
    fixture.os(Os::Linux);
    fixture.settle();
    fixture.key(Key::F10, Modifiers::NONE).settle();
    fixture.key(Key::ArrowDown, Modifiers::NONE).settle();
    assert_eq!(fixture.focused_stop().map(|(id, _)| id), first.get(), "the menu opened by key focuses its first row");
    let recent = fixture.by_label("Recent").expect("the menu is open");
    fixture.access(AccessActionKind::Click, &recent).settle();
    fixture.idle(3);
    let report = fixture.by_label("Report.txt").expect("the submenu stays open in the frames after the click");
    assert!(report.rect.is_positive(), "the submenu's row is on screen: {report:?}");
}

/// With the focus on a submenu row that a click opened, each Escape closes one level: the first the submenu, leaving
/// the menu open with the focus on the row, the second the menu. Guards against an Escape that reached no level while
/// the focus sat on the row below the open submenu, so the menu stayed open and swallowed the next click (craft-review
/// comments: the filter's Checkmark submenu).
#[trial]
fn each_escape_at_a_clicked_submenu_row_closes_one_level() {
    use egui::{Key, Modifiers};
    let mut fixture = open_menu();
    let recent = fixture.by_label("Recent").expect("the menu is open");
    fixture.click(&recent).settle();
    assert!(fixture.by_label("Report.txt").is_some(), "the click opens the submenu");
    fixture.key(Key::Escape, Modifiers::NONE).settle();
    assert!(fixture.by_label("Report.txt").is_none(), "the first Escape closes the submenu");
    assert!(fixture.by_label("Recent").is_some(), "the first Escape leaves the menu open");
    assert_eq!(fixture.tree().name_of(fixture.tree().focused_key()), Some("Recent"), "the focus stays on the submenu's row");
    fixture.key(Key::Escape, Modifiers::NONE).settle();
    assert!(fixture.by_label("Recent").is_none(), "the second Escape closes the menu");
}

/// A script's click on a submenu row keeps its submenu open while the pointer rests, unmoved since an earlier move,
/// over another row of the menu: only the pointer's motion takes the level over. Guards against a resting pointer's
/// row that shut the clicked row's submenu on the next frame (LoopCraft journey 2: Tools, then Transpose).
#[trial]
fn a_resting_pointer_over_another_row_leaves_a_clicked_submenu_open() {
    use craft_ui::testing::focus::AccessActionKind;
    let mut fixture = open_menu();
    let new = fixture.by_label("New").expect("the menu is open").center();
    fixture.frame(vec![pointer::moved(new)]).idle(1);
    let templates = fixture.by_label("Templates").expect("the menu is open");
    fixture.access(AccessActionKind::Click, &templates).settle();
    fixture.idle(3);
    let blank = fixture.by_label("Blank").expect("the submenu stays open under the resting pointer");
    assert!(blank.rect.is_positive(), "the submenu's row is on screen: {blank:?}");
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

/// In a narrow window a submenu covers rows of its parent menu, below its own row or above it. A held press released
/// there runs the submenu's item alone, and the covered row does not close the submenu under the drag
/// (storytold/photocraft#27029).
#[trial]
fn a_held_press_over_a_submenu_does_not_reach_the_parent_row_it_covers() {
    let names = ["Report.txt", "Notes.txt", "Plan.txt", "Budget.txt"];
    for (opener_top, covered_row) in [(0.0, "After"), (215.0, "Before")] {
        let ran = Rc::new(Cell::new((0, 0)));
        let runs = ran.clone();
        let mut fixture = Fixture::new(move |ui| {
            ui.add_space(opener_top);
            let opener = Button::new("Open").show(ui);
            let (mut inner, mut covered) = runs.get();
            Menu::new("Parent menu").opened_by(&opener, Trigger::Press).show(ui, |ui, _| {
                MenuItem::new("A command label long enough to fill the window before the submenu opens").show(ui);
                covered += i32::from(MenuItem::new("Before").show(ui).ran);
                Menu::submenu_row(ui, "Recent", |ui, _| {
                    for name in names {
                        inner += i32::from(MenuItem::new(name).show(ui).ran);
                    }
                });
                covered += i32::from(MenuItem::new("After").show(ui).ran);
            });
            runs.set((inner, covered));
        });
        fixture.window(egui::vec2(190.0, 260.0)).settle();
        let opener = fixture.by_label("Open").expect("the opener");
        fixture.press(&opener).idle(2);
        let row = fixture.by_label(covered_row).expect("the menu is open").rect;
        let recent = fixture.by_label("Recent").expect("the menu is open").center();
        fixture.frame(vec![pointer::moved(recent)]).idle(2);
        let items = names.map(|name| fixture.by_label(name).expect("the held press opens the submenu").center());
        let Some(over) = items.into_iter().find(|item| row.contains(*item)) else {
            panic!("the submenu covers {covered_row}: {items:?}, {row:?}");
        };
        fixture.frame(vec![pointer::moved(over)]).idle(30);
        assert!(fixture.by_label("Report.txt").is_some(), "{covered_row} leaves the submenu over it open");
        fixture.release_at(over).settle();
        assert_eq!(ran.get(), (1, 0), "only the submenu's item runs, not {covered_row}");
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

/// A swatch picked in a submenu whose body is a swatch table, not menu rows, by a press that is no activation (a
/// secondary click, which a palette takes as a pick) closes the whole chain through `Menu::close_after_pick`, as a
/// row's run does: the submenu and the menu it opened from both close.
#[trial]
fn a_pick_in_a_submenu_body_closes_the_whole_chain() {
    let swatches: Vec<(Label, Srgba)> = vec![("Red".into(), Srgba::rgb(0.86, 0.24, 0.2)), ("Blue".into(), Srgba::rgb(0.22, 0.42, 0.86))];
    let mut selection = Selection::single(0usize);
    let mut fixture = Fixture::new(move |ui| {
        let opener = Button::new("Open").show(ui);
        Menu::new("Main").opened_by(&opener, Trigger::Click).show(ui, |ui, _| {
            MenuItem::new("New").show(ui);
            Menu::submenu_row(ui, "Color", |ui, _| {
                let table = SwatchTable::new("Color", &swatches)
                    .activate(ActivateOn::Click)
                    .primary_picks(false)
                    .selection(Bind::bound(&mut selection))
                    .show_all(ui);
                let secondary = ui.input(|input| {
                    input.pointer.button_pressed(egui::PointerButton::Secondary) || input.pointer.button_released(egui::PointerButton::Secondary)
                });
                if table.selected.is_some() && secondary {
                    Menu::close_after_pick(ui);
                }
            });
        });
    });
    fixture.settle();
    let opener = fixture.by_label("Open").expect("the opener");
    fixture.click(&opener);
    fixture.settle();
    let color = fixture.by_label("Color").expect("the menu is open").center();
    fixture.frame(vec![pointer::moved(color)]).idle(1);
    let blue = fixture.by_label("Blue").expect("premise: the submenu is open").center();
    fixture.frame(vec![pointer::moved(blue), pointer::secondary(blue, true)]);
    fixture.frame(vec![pointer::secondary(blue, false)]);
    fixture.settle();
    assert!(fixture.by_label("Blue").is_none(), "the submenu closes on the pick");
    assert!(fixture.by_label("New").is_none(), "the menu the submenu opened from closes too");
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
