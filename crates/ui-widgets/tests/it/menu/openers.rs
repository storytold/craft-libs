//! Menus and their openers: a context menu over a popover, and a second opener's menu beside an open one.

use craft_behavior::IconId;
use craft_ui::buttons::{Button, IconButton, PopupMark};
use craft_ui::contract::{Bind, PopupKind, Props as _, Role, Show as _, ShowContainer as _, Trigger};
use craft_ui::menu::{Menu, MenuItem};
use craft_ui::popover::Popover;
use craft_ui::runtime::commands::{self, CommandSet as _, EditCommands, FireSource};
use craft_ui::runtime::env::Direction;
use craft_ui::runtime::frame::take_output;
use craft_ui::testing::{Fixture, pointer, trial};
use egui::{Pos2, Rect, Shape, pos2};
use std::cell::Cell;
use std::rc::Rc;

fn menu_rect(fixture: &Fixture) -> Option<egui::Rect> {
    fixture.by_role(Role::MENU).first().map(|menu| menu.rect)
}

/// A context menu opened over the popover it was opened from takes the click on its row: the row runs and the menu
/// closes, and the popover stays open below it.
#[trial]
fn a_menu_opened_from_a_popover_takes_a_click_on_its_row() {
    let ran = Rc::new(Cell::new(false));
    let seen = ran.clone();
    let mut fixture = Fixture::new(move |ui| {
        let opener = Button::new("Brush").show(ui);
        let mut open = true;
        Popover::new("Brush options", Bind::bound(&mut open)).opened_by(&opener).show(ui, |ui, _| {
            let target = Button::new("Target").show(ui);
            Button::new("Reset").show(ui);
            Button::new("Swap").show(ui);
            Menu::context("Target menu", &target).show(ui, |ui, _| {
                if MenuItem::new("Delete").show(ui).ran {
                    seen.set(true);
                }
            });
        });
    });
    fixture.settle();
    let at = fixture.by_label("Target").expect("the target has a node").center();
    fixture.frame(vec![pointer::moved(at)]);
    fixture.frame(vec![pointer::secondary(at, true)]);
    fixture.frame(vec![pointer::secondary(at, false)]);
    fixture.settle();
    let delete = fixture.by_label("Delete").expect("a secondary click on the target opens the menu");
    let popover = fixture.by_role(Role::DIALOG).first().map(|popover| popover.rect).expect("the popover is open");
    let over = popover.intersect(delete.rect);
    assert!(over.is_positive(), "the row lies over the popover");
    let at = over.center();
    assert!(popover.contains(at) && delete.rect.contains(at), "the click point is inside both the popover and the row");
    fixture.click_at(at);
    fixture.settle();
    assert!(ran.get(), "the click ran the row");
    assert!(menu_rect(&fixture).is_none(), "the menu closed");
    assert!(fixture.by_label("Reset").is_some(), "the popover stays open");
}

/// Right-clicks at `at`: move, secondary press, secondary release.
fn right_click(fixture: &mut Fixture, at: egui::Pos2) {
    fixture.frame(vec![pointer::moved(at)]);
    fixture.frame(vec![pointer::secondary(at, true)]);
    fixture.frame(vec![pointer::secondary(at, false)]);
    fixture.settle();
}

/// A row whose run also closes the popover its menu was opened from leaves no close behind: when the popover opens
/// again, a right-click opens the menu and it stays open. The menu runs only while its list reports a request, as a
/// collection's menu does, so its owner does not run between the close and the next opening.
#[trial]
fn a_context_menu_opens_again_after_its_row_closed_the_popover_it_hangs_in() {
    use craft_behavior::keyed;
    use craft_ui::contract::ShowCollection as _;
    use craft_ui::list::{List, ListRow};
    let open = Rc::new(Cell::new(false));
    let shared = open.clone();
    let mut fixture = Fixture::new(move |ui| {
        if Button::new("Patterns").show(ui).clicked() {
            shared.set(true);
        }
        let mut is_open = shared.get();
        Popover::new("Pattern list", Bind::bound(&mut is_open)).show(ui, |ui, _| {
            let keys = [0_usize, 1];
            let source = keyed(&keys, |key: &usize| *key);
            let out = List::new("Patterns").show_items(ui, &source, &mut |key, _| ListRow::new(format!("Pattern {}", key + 1)));
            if out.menu.is_some() {
                Menu::context("Pattern menu", &out.response).show(ui, |ui, _| {
                    // The pick closes the list in the pass it runs, as an app that closes its picker on a choice does.
                    if MenuItem::new("Rename").show(ui).ran {
                        shared.set(false);
                    }
                });
            }
        });
        if !is_open {
            shared.set(false);
        }
    });
    fixture.settle();
    let open_list = |fixture: &mut Fixture| {
        let opener = fixture.by_label("Patterns").expect("the list's opener");
        fixture.advance(1.0).click(&opener).settle();
        fixture.by_label("Pattern 1").expect("a click on the opener shows the list").center()
    };
    let row = open_list(&mut fixture);
    right_click(&mut fixture, row);
    let rename = fixture.by_label("Rename").expect("a right-click on the row opens its menu");
    fixture.advance(1.0).click(&rename).settle();
    assert!(!open.get() && fixture.by_label("Pattern 1").is_none(), "the row's run closed the list");

    let row = open_list(&mut fixture);
    fixture.advance(1.0);
    right_click(&mut fixture, row);
    assert!(fixture.by_label("Rename").is_some(), "the menu opens again and stays open");
}

#[trial]
fn a_context_menu_beneath_a_popover_does_not_open_from_its_click() {
    let mut fixture = Fixture::new(|ui| {
        let background = Button::new("Background").show_at(ui, Rect::from_min_max(pos2(0.0, 0.0), pos2(500.0, 500.0)));
        Menu::context("Background menu", &background).show(ui, |ui, _| {
            MenuItem::new("Background action").show(ui);
        });
        let opener = Button::new("Open popover").show(ui);
        let mut open = true;
        Popover::new("Floating", Bind::bound(&mut open)).opened_by(&opener).show(ui, |ui, _| {
            let target = Button::new("Floating target").show(ui);
            Menu::context("Floating menu", &target).show(ui, |ui, _| {
                MenuItem::new("Floating action").show(ui);
            });
        });
    });
    fixture.settle();
    let at = fixture.by_label("Floating target").expect("floating target").center();
    right_click(&mut fixture, at);
    assert!(fixture.by_label("Floating action").is_some(), "the floating menu opens");
    assert!(fixture.by_label("Background action").is_none(), "the covered menu stays closed");
}

/// A secondary click on a press menu's button opens its menu, as a primary press does.
#[trial]
fn a_secondary_click_on_a_press_menu_button_opens_its_menu() {
    let mut fixture = Fixture::new(|ui| {
        let opener = Button::new("Layers").show(ui);
        Menu::new("Layers menu").opened_by(&opener, Trigger::Press).show(ui, |ui, _| {
            MenuItem::new("New layer").show(ui);
        });
    });
    fixture.settle();
    let at = fixture.by_label("Layers").expect("the button").center();
    right_click(&mut fixture, at);
    assert!(fixture.by_label("New layer").is_some(), "the secondary click opened the menu");
    let menu = menu_rect(&fixture).expect("the menu is open");
    let button = fixture.by_label("Layers").expect("the button").rect;
    assert!(menu.min.y >= button.max.y - 1.0 || menu.max.y <= button.min.y + 1.0, "the menu hangs from the button, not the pointer");
}

#[trial]
fn a_press_menu_ignores_the_previous_release_in_its_opening_pass() {
    let ran = Rc::new(Cell::new(0));
    let seen = ran.clone();
    let mut fixture = Fixture::new(move |ui| {
        let opener = Button::new("Layers").show(ui);
        Menu::new("Layers menu").opened_by(&opener, Trigger::Press).show(ui, |ui, _| {
            if MenuItem::new("New layer").show(ui).ran {
                seen.set(seen.get() + 1);
            }
        });
    });
    fixture.settle();
    let opener = fixture.by_label("Layers").expect("the button");
    fixture.press(&opener).settle();
    let row = fixture.by_label("New layer").expect("the visible row").center();
    assert!(!opener.rect.contains(row), "the row lies outside the opener");
    fixture.release(&opener).settle();
    fixture.key(egui::Key::Escape, egui::Modifiers::NONE).settle();
    assert!(fixture.by_label("New layer").is_none(), "the menu is closed before the two-press sequence");

    fixture.frame(vec![pointer::press(row)]).settle();
    fixture.frame(vec![pointer::release(row), pointer::press(opener.center())]).settle();
    assert_eq!(ran.get(), 0, "the earlier release does not pick a row in the new menu");
    assert!(fixture.by_label("New layer").is_some(), "the later press opens the menu");

    fixture.frame(vec![pointer::moved(row)]).settle();
    fixture.frame(vec![pointer::release(row)]).settle();
    assert_eq!(ran.get(), 1, "the release that belongs to the opening press picks the row");
}

#[trial]
fn a_press_menu_does_not_pick_a_row_on_synthesized_release() {
    use craft_host::target::ShellInfo;
    use craft_ui::runtime::InstallSpec;
    use craft_ui::testing::Frames;
    use craft_ui::testing::windows::{FakeSystem, HeldButtons};
    use std::sync::Arc;

    for cancelled in [false, true] {
        let system = Arc::new(FakeSystem::new());
        let mut frames = Frames::uninstalled();
        craft_ui::install(&frames.ctx, InstallSpec::new(ShellInfo::default(), system.clone())).unwrap();
        let opener_at = Cell::new(None);
        let item_at = Cell::new(None);
        let ran = Cell::new(0);
        let mut show = |ui: &mut egui::Ui| {
            let opener = Button::new("Layers").show(ui);
            opener_at.set(Some(opener.response.rect.center()));
            Menu::new("Layers menu").opened_by(&opener, Trigger::Press).show(ui, |ui, _| {
                let item = MenuItem::new("New layer").show(ui);
                item_at.set(Some(item.response.rect.center()));
                ran.set(ran.get() + usize::from(item.ran));
            });
        };
        frames.idle(3, &mut show);
        let opener = opener_at.get().expect("the opener is shown");
        system.set_buttons_held(Some(HeldButtons::PRIMARY));
        frames.frame(vec![pointer::moved(opener), pointer::press(opener)], &mut show);
        let row = item_at.get().expect("the held press opened the menu");
        frames.frame(vec![pointer::moved(row)], &mut show);
        assert_eq!(ran.get(), 0, "moving onto a row never runs it");

        let events = if cancelled {
            // The host knows the button is up, but delivered no release to this window.
            system.set_buttons_held(Some(HeldButtons::NONE));
            vec![]
        } else {
            vec![pointer::release(row)]
        };
        frames.frame(events, &mut show);
        assert_eq!(ran.get(), usize::from(!cancelled), "only a real release picks the row");
    }
}

/// A right-click elsewhere on the widget while its context menu is open moves the menu to the new point.
#[trial]
fn a_new_right_click_moves_an_open_context_menu_to_the_pointer() {
    let mut fixture = Fixture::new(|ui| {
        let target = Button::new("A wide target to right-click at either end").show(ui);
        Menu::context("Target menu", &target).show(ui, |ui, _| {
            MenuItem::new("Copy").show(ui);
            MenuItem::new("Paste").show(ui);
        });
    });
    fixture.settle();
    let target = fixture.by_label("A wide target to right-click at either end").expect("the target").rect;
    let (first, second) = (target.left_center() + egui::vec2(8.0, 0.0), target.right_center() - egui::vec2(8.0, 0.0));
    right_click(&mut fixture, first);
    let before = menu_rect(&fixture).expect("the first right-click opens the menu");
    assert!((before.min.x - first.x).abs() < 8.0, "the menu opens at the pointer");
    right_click(&mut fixture, second);
    let after = menu_rect(&fixture).expect("the menu is open after the second right-click");
    assert!(after.min.x > before.min.x + 40.0, "the menu moved to the second point: {before:?} then {after:?}");
}

/// A right-click on a second opener while a menu is open closes that menu and opens the second one, as it does on the
/// opener of a closed one: the press lay outside the menu it closed, not outside the menu it opened. A press is judged
/// against the menus the pass before it showed: one that appears in the press's own pass comes after that record, and
/// the press is not outside it.
#[trial]
fn a_right_click_on_a_second_opener_closes_the_open_menu_and_opens_its_own() {
    const FIRST: Rect = Rect { min: Pos2::new(8.0, 8.0), max: Pos2::new(200.0, 32.0) };
    const SECOND: Rect = Rect { min: Pos2::new(8.0, 240.0), max: Pos2::new(200.0, 264.0) };
    let mut fixture = Fixture::new(|ui| {
        let first = Button::new("First target").show_at(ui, FIRST);
        Menu::context("First menu", &first).show(ui, |ui, _| {
            MenuItem::new("First action").show(ui);
        });
        let second = Button::new("Second target").show_at(ui, SECOND);
        Menu::context("Second menu", &second).show(ui, |ui, _| {
            MenuItem::new("Second action").show(ui);
        });
    });
    fixture.settle();
    let (first, second) = (FIRST.center(), SECOND.center());
    right_click(&mut fixture, first);
    let open = menu_rect(&fixture).expect("the right-click on the first target opens its menu");
    assert!(fixture.by_label("First action").is_some(), "the first menu is open");
    assert!(fixture.by_label("Second action").is_none(), "and only the first menu");
    assert!(!open.contains(second), "the second target stands clear of the open menu: {open:?} {second:?}");
    // A user's right-click: the press closes the first menu, its release opens the second.
    right_click(&mut fixture, second);
    assert!(fixture.by_label("Second action").is_some(), "the right-click on the second target opens its menu");
    assert!(fixture.by_label("First action").is_none(), "the first menu closed");
    // A press in the pass a menu appears in: a double right-click on the first target, its second press in the frame of
    // the release that opens the first menu. That press is the frame's one press, and it lands outside the zone the
    // frame begins with, which the second menu still set in the pass it closed, so the pass records it. The first menu
    // appears in that same pass, after the record was made, and the record is not for it.
    fixture.frame(vec![pointer::moved(first)]).frame(vec![pointer::secondary(first, true)]);
    fixture.frame(vec![pointer::secondary(first, false), pointer::secondary(first, true)]).settle();
    assert!(fixture.by_label("First action").is_some(), "the press recorded in the pass the first menu appears in does not close it");
    assert!(fixture.by_label("Second action").is_none(), "and the second menu closed");
}

/// A menu request retains its point until an image arrives from the clipboard in a later frame.
#[trial]
fn context_menu_paste_delivers_image_at_the_requested_point() {
    let mut fixture = Fixture::new(|ui| {
        let target = Button::new("Target").show(ui);
        let mut paste = false;
        Menu::context("Target menu", &target).show(ui, |ui, _| {
            if MenuItem::new("Paste").show(ui).ran {
                paste = true;
            }
        });
        if paste {
            commands::request_paste_at(ui.ctx(), egui::pos2(120.0, 180.0));
        }
    });
    fixture.settle();
    let at = fixture.by_label("Target").expect("target").center();
    right_click(&mut fixture, at);
    let paste = fixture.by_label("Paste").expect("paste menu item");
    fixture.click(&paste);
    fixture.frame(vec![egui::Event::PasteImage(std::sync::Arc::new(egui::ColorImage::filled([2, 2], egui::Color32::RED)))]).settle();
    let fired = take_output(fixture.ctx()).fired;
    assert!(
        fired
            .iter()
            .any(|fired| fired.pasted.as_ref().is_some_and(|content| content.image.is_some()) && fired.paste_at == Some(egui::pos2(120.0, 180.0))),
        "{fired:?}"
    );
}

/// With a context menu open, a paste event (the platform's answer to ⌘V) behind it reaches nothing: no Paste runs
/// and the menu stays. Edit ▸ Paste from a native menu, which no component of the window fires, closes the menu, as a
/// key's command does, and runs.
#[trial]
fn a_paste_behind_a_context_menu_runs_nothing_and_a_native_edit_paste_closes_it() {
    let mut fixture = Fixture::new(|ui| {
        let target = Button::new("Target").show(ui);
        Menu::context("Target menu", &target).show(ui, |ui, _| {
            MenuItem::new("Copy").show(ui);
        });
    });
    fixture.settle();
    let at = fixture.by_label("Target").expect("the target").center();
    right_click(&mut fixture, at);
    assert!(menu_rect(&fixture).is_some(), "the context menu is open");
    let fired = |fixture: &Fixture| take_output(fixture.ctx()).fired.into_iter().map(|fired| fired.command.id).collect::<Vec<_>>();
    fired(&fixture);
    fixture.frame(vec![egui::Event::Paste("clipboard text".to_owned())]).settle();
    assert!(fired(&fixture).is_empty(), "the paste behind the menu ran nothing");
    assert!(menu_rect(&fixture).is_some(), "the menu stays open");
    commands::fire(fixture.ctx(), EditCommands::Paste, FireSource::Menu);
    fixture.settle();
    assert!(menu_rect(&fixture).is_none(), "Edit ▸ Paste closed the menu");
    assert_eq!(fired(&fixture), [EditCommands::Paste.id()], "and ran");
}

/// An icon button that opens a menu hangs the dropdown arrow under the end edge of its glyph, inside the button and
/// clear of the glyph, in either reading direction; a tool group's button shows the corner triangle instead.
#[trial]
fn a_menu_button_hangs_its_arrow_under_the_end_of_its_glyph() {
    const BUTTON: Rect = Rect { min: pos2(20.0, 20.0), max: pos2(44.0, 44.0) };
    for direction in [Direction::Ltr, Direction::Rtl] {
        let at_end = |x: f32| if direction == Direction::Rtl { x < BUTTON.center().x } else { x > BUTTON.center().x };
        for mark in [PopupMark::Menu, PopupMark::ToolGroup] {
            let mut fixture = Fixture::new(move |ui| {
                IconButton::new(IconId::new("plus")).label("Add").popup(PopupKind::Menu).popup_mark(mark).show_at(ui, BUTTON);
            });
            fixture.direction(direction).settle();
            let shapes = fixture.frame_shapes();
            let meshes = |textured: bool| {
                shapes
                    .iter()
                    .filter_map(move |shape| match shape {
                        Shape::Mesh(mesh) if (mesh.texture_id != egui::TextureId::default()) == textured => Some(mesh.calc_bounds()),
                        _ => None,
                    })
                    .collect::<Vec<_>>()
            };
            let glyph = *meshes(true).first().expect("the glyph");
            let arrows: Vec<_> = shapes
                .iter()
                .filter_map(|shape| match shape {
                    Shape::Path(path) if !path.closed => Some((Rect::from_points(&path.points), path.visual_bounding_rect())),
                    _ => None,
                })
                .collect();
            match mark {
                PopupMark::Menu => {
                    let [(points, painted)] = arrows[..] else { panic!("{direction:?}: one arrow, not {arrows:?}") };
                    assert!(BUTTON.contains_rect(painted), "{direction:?}: the arrow {painted:?} leaves the button");
                    assert!(points.top() >= glyph.bottom() - 0.5, "{direction:?}: the arrow {points:?} covers the glyph {glyph:?}");
                    assert!(at_end(points.center().x), "{direction:?}: the arrow {points:?} is not at the end edge");
                    assert!(meshes(false).is_empty(), "{direction:?}: a menu button shows no corner triangle");
                }
                _ => {
                    assert!(arrows.is_empty(), "{direction:?}: a tool group shows no arrow");
                    let triangle = *meshes(false).first().expect("the corner triangle");
                    assert!(BUTTON.contains_rect(triangle) && at_end(triangle.center().x), "{direction:?}: the triangle {triangle:?}");
                }
            }
        }
    }
}

/// Both click and press openers accept a screen reader's activation, not only a pointer press.
#[trial]
fn a_menu_opener_accepts_accessibility_activation() {
    for trigger in [Trigger::Click, Trigger::Press] {
        let mut fixture = Fixture::new(move |ui| {
            let opener = IconButton::new(IconId::new("settings")).label("Options").popup(PopupKind::Menu).show(ui);
            Menu::new("Options menu").opened_by(&opener.response, trigger).show(ui, |ui, _| {
                MenuItem::new("An option").show(ui);
            });
        });
        fixture.settle();
        fixture.key(egui::Key::Escape, egui::Modifiers::NONE).settle();
        let opener = fixture.by_label("Options").expect("the opener");
        fixture.access(craft_ui::testing::focus::AccessActionKind::Click, &opener).settle();
        assert!(fixture.by_label("An option").is_some(), "{trigger:?} opens through accessibility");
        assert!(!craft_ui::runtime::focus::keyboard_in_menu(fixture.ctx()), "an accessibility activation does not inherit an earlier key");
        fixture.key(egui::Key::ArrowDown, egui::Modifiers::NONE).settle();
        assert!(craft_ui::runtime::focus::keyboard_in_menu(fixture.ctx()), "a later key drives the menu");
    }
}

/// A context menu opened near the top edge of the window, taller than the room above its pointer, stays inside the
/// window (it hangs below the pointer, not clipped above it).
#[trial]
fn a_context_menu_near_the_top_stays_inside_the_window() {
    let mut fixture = Fixture::new(|ui| {
        let (rect, _) = ui.allocate_exact_size(egui::vec2(400.0, 300.0), egui::Sense::click());
        let target = ui.interact(rect, ui.scope_id().with("area"), egui::Sense::click());
        Menu::context("Page menu", &target).show(ui, |ui, _| {
            for name in ["Copy", "Paste", "Select All", "Rotate", "Delete", "Insert", "Extract", "Print", "Properties", "More"] {
                MenuItem::new(name).show(ui);
            }
        });
    });
    fixture.room(egui::vec2(400.0, 300.0));
    fixture.settle();
    right_click(&mut fixture, pos2(150.0, 2.0));
    let menu = menu_rect(&fixture).expect("the menu opened");
    let window = Rect::from_min_size(pos2(0.0, 0.0), egui::vec2(400.0, 300.0));
    assert!(menu.min.y >= window.min.y - 0.5 && menu.max.y <= window.max.y + 0.5, "the menu lies inside the window: {menu:?}");
}

/// Edit ▸ Paste fired at the app reaches it at once with no content by default; an app that reads the clipboard
/// through the board (`CommandInput::paste_reads_clipboard`) gets it with the clipboard's text once the platform
/// answers, as ⌘V's paste does.
#[trial]
fn a_menu_paste_reads_the_clipboard_when_the_app_asks() {
    for reads in [false, true] {
        let mut fixture = Fixture::new(|ui| {
            Button::new("Target").show(ui);
        });
        fixture.commands(commands::CommandInput::new().paste_reads_clipboard(reads)).settle();
        let _ = take_output(fixture.ctx());
        commands::fire(fixture.ctx(), EditCommands::Paste, FireSource::Menu);
        fixture.settle();
        let now = take_output(fixture.ctx()).fired;
        if !reads {
            assert!(now.iter().any(|fired| fired.command.id == EditCommands::Paste.id() && fired.pasted.is_none()), "at once: {now:?}");
            continue;
        }
        assert!(now.is_empty(), "the paste waits for the platform's clipboard: {now:?}");
        fixture.frame(vec![egui::Event::Paste("clipboard text".to_owned())]).settle();
        let later = take_output(fixture.ctx()).fired;
        assert!(
            later.iter().any(|fired| fired.command.id == EditCommands::Paste.id()
                && fired.source == FireSource::Menu
                && fired.pasted.as_ref().and_then(|content| content.text.as_deref()) == Some("clipboard text")),
            "the paste arrives with the clipboard's text: {later:?}"
        );
    }
}

/// Space on a focused icon button that opens a menu opens the menu, as a click does.
#[trial]
fn space_on_a_focused_menu_opener_opens_its_menu() {
    let mut fixture = Fixture::new(|ui| {
        let opener = IconButton::new(IconId::new("menu")).popup(PopupKind::Menu).label("Panel menu").show(ui);
        Menu::new("Panel menu").opened_by(&opener, Trigger::Click).show(ui, |ui, _| {
            MenuItem::new("Clear All").show(ui);
        });
    });
    fixture.settle();
    fixture.key(egui::Key::Tab, egui::Modifiers::NONE).settle();
    fixture.key(egui::Key::Space, egui::Modifiers::NONE).settle();
    assert!(fixture.by_label("Clear All").is_some(), "Space on the focused opener opens the menu");
}

/// A menu opened from the keyboard is driven by the keyboard: Space on the focused opener opens it with its first row
/// lit, and Return then runs that row and closes the menu.
#[trial]
fn return_in_a_menu_opened_by_space_runs_its_first_row() {
    let ran = Rc::new(Cell::new(None::<&'static str>));
    let seen = ran.clone();
    let mut fixture = Fixture::new(move |ui| {
        let opener = IconButton::new(IconId::new("menu")).popup(PopupKind::Menu).label("Panel menu").show(ui);
        Menu::new("Panel menu").opened_by(&opener, Trigger::Click).show(ui, |ui, _| {
            for row in ["Clear All", "Reset"] {
                if MenuItem::new(row).show(ui).ran {
                    seen.set(Some(row));
                }
            }
        });
    });
    fixture.settle();
    fixture.key(egui::Key::Tab, egui::Modifiers::NONE).settle();
    fixture.key(egui::Key::Space, egui::Modifiers::NONE).settle();
    assert!(fixture.by_label("Clear All").is_some(), "Space on the focused opener opens the menu");
    fixture.key(egui::Key::Enter, egui::Modifiers::NONE).settle();
    assert_eq!(ran.get(), Some("Clear All"), "Return runs the menu's first row");
    assert!(menu_rect(&fixture).is_none(), "running the row closes the menu");
}

/// A menu the pointer opened puts its first row in focus without lighting it; when that row opens a submenu, Return
/// with no row lit only closes the menu and opens no submenu, and with a row lit under the pointer it runs that row.
#[trial]
fn return_in_a_pointer_opened_menu_whose_first_row_opens_a_submenu() {
    let ran = Rc::new(Cell::new(None::<&'static str>));
    let seen = ran.clone();
    let mut fixture = Fixture::new(move |ui| {
        let opener = Button::new("Open").show(ui);
        Menu::new("Main").opened_by(&opener, Trigger::Click).show(ui, |ui, _| {
            Menu::submenu_row(ui, "Recent", |ui, _| {
                MenuItem::new("Report.txt").show(ui);
            });
            for row in ["Clear All", "Reset"] {
                if MenuItem::new(row).show(ui).ran {
                    seen.set(Some(row));
                }
            }
        });
    });
    fixture.settle();
    let open = |fixture: &mut Fixture| {
        let opener = fixture.by_label("Open").expect("the opener");
        fixture.advance(1.0).click(&opener).settle();
        assert!(fixture.by_label("Clear All").is_some(), "a click on the opener opens the menu");
    };
    open(&mut fixture);
    fixture.key(egui::Key::Enter, egui::Modifiers::NONE).settle();
    assert!(fixture.by_label("Clear All").is_none(), "Return with no row lit closes the menu");
    assert!(fixture.by_label("Report.txt").is_none(), "and opens no submenu");
    assert_eq!(ran.get(), None, "and runs no row");
    open(&mut fixture);
    let reset = fixture.by_label("Reset").expect("the Reset row").center();
    fixture.frame(vec![pointer::moved(reset)]).settle();
    fixture.key(egui::Key::Enter, egui::Modifiers::NONE).settle();
    assert_eq!(ran.get(), Some("Reset"), "Return runs the row the pointer lit");
    assert!(fixture.by_label("Clear All").is_none(), "and the run closes the menu");
}

/// A non-absorbing popover splits two absorbing menu chains. A press in the popover
/// outside the inner menu dismisses only that inner chain, not its ancestors.
fn nested_absorbing_menus() -> Fixture {
    let mut fixture = Fixture::new(|ui| {
        let opener = Button::new("Open outer menu").show(ui);
        Menu::new("Outer menu").opened_by(&opener, Trigger::Click).show(ui, |ui, _| {
            let opener = Button::new("Open nested popover").show(ui);
            Popover::new("Nested popover", Bind::kept()).overlay(|overlay| overlay.opened_by(&opener, Trigger::Click)).show(ui, |ui, _| {
                let opener = Button::new("Open inner menu").show(ui);
                ui.add_space(140.0);
                Button::new("Inside popover").show(ui);
                Menu::new("Inner menu").opened_by(&opener, Trigger::Click).show(ui, |ui, _| {
                    MenuItem::new("Nested action").show(ui);
                });
            });
        });
        Button::new("Outside all layers").show_at(ui, Rect::from_min_max(pos2(600.0, 400.0), pos2(780.0, 440.0)));
    });
    fixture.settle();
    for label in ["Open outer menu", "Open nested popover", "Open inner menu"] {
        let opener = fixture.by_label(label).expect("the next layer's opener is shown");
        fixture.click(&opener).settle();
    }
    assert_eq!(nested_menu_states(&fixture), (true, true, true), "all three real widget layers opened");
    fixture
}

fn nested_menu_states(fixture: &Fixture) -> (bool, bool, bool) {
    (fixture.by_label("Open nested popover").is_some(), fixture.by_label("Inside popover").is_some(), fixture.by_label("Nested action").is_some())
}

#[trial]
fn a_press_in_a_nested_popover_closes_only_its_inner_menu() {
    let mut fixture = nested_absorbing_menus();
    let at = fixture.by_label("Inside popover").expect("the popover control").center();
    let popover = fixture.by_role(Role::DIALOG).first().expect("the popover layer").rect;
    let action = fixture.by_label("Nested action").expect("the inner menu row").center();
    let menu = fixture.by_role(Role::MENU).into_iter().find(|menu| menu.rect.contains(action)).expect("the inner menu layer").rect;
    let anchor = fixture.by_label("Open inner menu").expect("the inner menu anchor").rect;
    assert!(popover.contains(at) && !menu.contains(at) && !anchor.contains(at), "press is inside B but outside C and C's anchor");
    fixture.frame(vec![pointer::moved(at), pointer::press(at)]).settle();
    let states = nested_menu_states(&fixture);
    eprintln!("inside B outside C: A={}, B={}, C={}", states.0, states.1, states.2);
    assert_eq!(states, (true, true, false), "only the inner absorbing menu closes");
}

#[trial]
fn a_press_outside_nested_menu_chains_closes_the_whole_family() {
    let mut fixture = nested_absorbing_menus();
    let at = fixture.by_label("Outside all layers").expect("the outside control").center();
    assert!(fixture.by_role(Role::MENU).iter().chain(fixture.by_role(Role::DIALOG).iter()).all(|layer| !layer.rect.contains(at)));
    fixture.frame(vec![pointer::moved(at), pointer::press(at)]).settle();
    let states = nested_menu_states(&fixture);
    eprintln!("outside all three: A={}, B={}, C={}", states.0, states.1, states.2);
    assert_eq!(states, (false, false, false), "both absorbing menus and their popover family close");
}

/// How the menu of [`cut_area`]'s area opens.
#[derive(Clone, Copy, Debug, PartialEq)]
enum AreaMenu {
    Context,
    Press,
    /// A context menu the app opens through its binding.
    Bound,
}

/// A component above and one below a scroll view 100 points high, which shows part of an area 400 points high. Each has a
/// menu of its own.
fn cut_area(menu: AreaMenu, open: &Rc<Cell<bool>>) -> Fixture {
    use craft_ui::contract::Scroll;
    use craft_ui::layout_components::Stack;
    let open = open.clone();
    let neighbour = |ui: &mut egui::Ui, name: &str| {
        let button = Button::new(name.to_owned()).show(ui);
        Menu::context(format!("{name} menu"), &button).show(ui, |ui, _| {
            MenuItem::new(format!("{name} action")).show(ui);
        });
    };
    let mut fixture = Fixture::new(move |ui| {
        neighbour(ui, "Above");
        Stack::new().id_salt("view").fill_width().scroll(Scroll::vertical()).room_height(100.0).show(ui, |ui, _| {
            let (_, rect) = ui.allocate_space(egui::vec2(200.0, 400.0));
            let area = Button::new("Area").show_at(ui, rect);
            let rows = |ui: &mut egui::Ui| {
                MenuItem::new("Area action").show(ui);
            };
            match menu {
                AreaMenu::Context => {
                    Menu::context("Area menu", &area).show(ui, |ui, _| rows(ui));
                }
                AreaMenu::Press => {
                    Menu::new("Area menu").opened_by(&area, Trigger::Press).show(ui, |ui, _| rows(ui));
                }
                AreaMenu::Bound => {
                    let mut shown = open.get();
                    Menu::context("Area menu", &area).open(Bind::bound(&mut shown)).show(ui, |ui, _| rows(ui));
                    open.set(shown);
                }
            }
        });
        neighbour(ui, "Below");
    });
    fixture.settle();
    fixture
}

/// A right-click opens the menu of what is under the pointer: an area its scroll view cuts opens its own menu where it
/// shows, and none where it lies hidden behind the components around the view. The release's position decides, also when
/// the pointer moves on in the same pass.
#[trial]
fn an_area_cut_by_its_scroll_view_opens_its_menu_only_where_it_shows() {
    let mut wrong = Vec::new();
    for menu in [AreaMenu::Context, AreaMenu::Press] {
        for (scrolled, over) in [(false, "view"), (false, "Below"), (true, "Above"), (true, "view"), (true, "Below")] {
            for moves_on in [false, true] {
                let mut fixture = cut_area(menu, &Rc::default());
                let (above, below) = (fixture.by_label("Above").expect("above"), fixture.by_label("Below").expect("below"));
                let view = pos2(above.center().x, f32::midpoint(above.rect.max.y, below.rect.min.y));
                if scrolled {
                    let top = |fixture: &Fixture| fixture.by_label("Area").expect("the area").rect.min.y;
                    let before = top(&fixture);
                    fixture.frame(vec![pointer::moved(view)]);
                    fixture.frame(vec![pointer::wheel(-150.0)]).settle();
                    assert!(top(&fixture) < before - 50.0, "the view scrolled");
                }
                let at = match over {
                    "Above" => above.center(),
                    "Below" => below.center(),
                    _ => view,
                };
                fixture.frame(vec![pointer::moved(at)]);
                fixture.frame(vec![pointer::secondary(at, true)]);
                let mut release = vec![pointer::secondary(at, false)];
                if moves_on {
                    // Not from the view onto Below: a component the pointer ends the pass over also asks for its menu.
                    release.push(pointer::moved(if over == "view" { below.center() + egui::vec2(0.0, 60.0) } else { view }));
                }
                fixture.frame(release);
                fixture.settle();
                let opened: Vec<_> =
                    ["Above", "Area", "Below"].into_iter().filter(|name| fixture.by_label(&format!("{name} action")).is_some()).collect();
                let own = if over == "view" { "Area" } else { over };
                if opened != [own] {
                    wrong.push(format!("{menu:?}, scrolled {scrolled}, over {over}, moves on {moves_on}: {opened:?}"));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "the menus that opened:\n{}", wrong.join("\n"));
}

/// A press cancelled under the pointer ends in a release and a leave in one pass, and opens no press menu.
#[trial]
fn a_right_click_whose_pointer_leaves_with_the_release_opens_no_press_menu() {
    for leaves in [false, true] {
        let mut fixture = Fixture::new(|ui| {
            let opener = Button::new("Layers").show(ui);
            Menu::new("Layers menu").opened_by(&opener, Trigger::Press).show(ui, |ui, _| {
                MenuItem::new("New layer").show(ui);
            });
        });
        fixture.settle();
        let at = fixture.by_label("Layers").expect("the button").center();
        fixture.frame(vec![pointer::moved(at)]);
        fixture.frame(vec![pointer::secondary(at, true)]);
        let mut release = vec![pointer::secondary(at, false)];
        release.extend(leaves.then_some(egui::Event::PointerGone));
        fixture.frame(release);
        fixture.settle();
        assert_eq!(fixture.by_label("New layer").is_some(), !leaves, "the pointer leaves: {leaves}");
    }
}

/// The menu key opens a cut area's menu: a key request has no pointer position to hide.
#[trial]
fn the_menu_key_opens_the_menu_of_an_area_its_scroll_view_cuts() {
    let mut fixture = cut_area(AreaMenu::Context, &Rc::default());
    fixture.key(egui::Key::Tab, egui::Modifiers::NONE).settle();
    fixture.key(egui::Key::Tab, egui::Modifiers::NONE).settle();
    let area = fixture.by_label("Area").expect("the area");
    assert_eq!(fixture.tree().focused_key(), area.node, "the area has the focus");
    fixture.key(egui::Key::F10, egui::Modifiers::SHIFT).settle();
    assert!(fixture.by_label("Area action").is_some(), "the menu key opens the area's menu");
}

/// A context menu its app opens hangs at the pointer over the part of the opener that shows, else from the opener.
#[trial]
fn a_context_menu_opened_by_its_app_hangs_at_the_pointer_only_over_the_visible_opener() {
    for (over_view, at_pointer) in [(true, true), (false, false)] {
        let open = Rc::new(Cell::new(false));
        let mut fixture = cut_area(AreaMenu::Bound, &open);
        let (above, below) = (fixture.by_label("Above").expect("above"), fixture.by_label("Below").expect("below"));
        let at = if over_view { pos2(above.center().x, f32::midpoint(above.rect.max.y, below.rect.min.y)) } else { below.center() };
        fixture.frame(vec![pointer::moved(at)]).settle();
        open.set(true);
        fixture.settle();
        let menu = menu_rect(&fixture).expect("the app opened the menu");
        assert_eq!(menu.min.distance(at) < 4.0, at_pointer, "over the view {over_view}: the menu at {menu:?}, the pointer at {at:?}");
    }
}
