//! The menu bar: what the help search finds, and the width its titles take.

use std::cell::Cell;
use std::rc::Rc;

use craft_behavior::PartKey;
use craft_host::target::Os;
use craft_i18n::Direction;
use craft_ui::contract::{Props as _, Show as _};
use craft_ui::menu::MenuItem;
use craft_ui::menu::bar::{MenuBar, MenuHelp, MenuTitle};
use craft_ui::menu::search::HelpEntry;
use craft_ui::runtime::commands::EditCommands;
use craft_ui::testing::{Fixture, trial};
use egui::{Event, Id, Key, Modifiers};

/// A menu bar with File, Edit and Help.
struct Rig {
    fixture: Fixture,
}

fn entries() -> Vec<HelpEntry> {
    // A help row shows its entry's label and runs its command; the results keep one row per command, so each entry has
    // its own.
    vec![
        HelpEntry::new(EditCommands::Paste, "Café").with_path(["Edit"]),
        HelpEntry::new(EditCommands::Copy, "Copy").with_english("Duplicate").with_path(["Edit"]),
        HelpEntry::new(EditCommands::Cut, "Cut").with_path(["Edit", "Clipboard"]),
    ]
}

fn rig(direction: Direction) -> Rig {
    let mut fixture = Fixture::new(move |ui| {
        let titles = vec![
            MenuTitle::new("&File", |ui| {
                MenuItem::new("&New").show(ui);
                MenuItem::new("&Save").show(ui);
            }),
            MenuTitle::new("&Edit", |ui| {
                MenuItem::new("Cu&t").show(ui);
            }),
            MenuTitle::new("&Help", |ui| {
                MenuItem::new("&About").show(ui);
            }),
        ];
        MenuBar::new("Main menu", titles).help(MenuHelp::new(2, &entries)).show(ui);
    });
    // The in-window menu bar and its Alt, F10 and letter keys are PC behaviour: a Mac app's menu bar is native.
    fixture.os(Os::Linux);
    fixture.direction(direction).settle();
    Rig { fixture }
}

impl Rig {
    fn open(&self, label: &str) -> bool {
        self.fixture.by_label(label).is_some()
    }
}

/// Regression: a view's own bar (`in_view`) followed the app menu's placement, so where the app menu lives in the OS
/// bar at the top of the screen (macOS) it showed nothing, as the app menu's bar rightly does there.
#[trial]
fn a_views_own_bar_shows_its_titles_where_the_app_menu_lives_in_the_os_bar() {
    for in_view in [false, true] {
        let mut fixture = Fixture::new(move |ui| {
            let titles = vec![MenuTitle::new("&File", |ui| {
                MenuItem::new("&New").show(ui);
            })];
            MenuBar::new("Menu", titles).in_view(in_view).keyboard(false).show(ui);
        });
        fixture.os(Os::Mac);
        fixture.settle();
        assert_eq!(fixture.by_label("File").is_some(), in_view, "in_view {in_view}: the bar shows its titles only as a view's own bar");
    }
}

#[trial]
fn help_search_ignores_accents_and_matches_the_english_label_and_the_path() {
    let mut rig = rig(Direction::Ltr);
    let help = rig.fixture.by_label("Help").expect("the Help title");
    rig.fixture.click(&help);
    rig.fixture.settle();
    let search = rig.fixture.by_label("Search menus").expect("the search field");
    rig.fixture.click(&search);
    // A row is found by the label it shows. "Café" runs Paste, but no node is named "Paste": the row's shortcut part is
    // named by its chord spoken, not by the command's label.
    for (typed, found, absent) in [("cafe", "Café", "Copy"), ("duplic", "Copy", "Café"), ("clipboard", "Cut", "Copy")] {
        rig.fixture.key(Key::A, Modifiers::COMMAND);
        rig.fixture.type_text(typed);
        rig.fixture.settle();
        assert!(rig.open(found), "{typed:?} finds the entry whose row reads {found:?}");
        assert!(!rig.open(absent), "{typed:?} leaves {absent:?} out");
    }
}

/// The bar owns its title menu and its nested submenu while they are open.
#[trial]
fn menu_bar_popup_ownership_follows_the_open_menu_family() {
    use craft_ui::menu::Menu;
    use craft_ui::runtime::overlay;
    use craft_ui::testing::pointer;

    let mut fixture = Fixture::new(|ui| {
        let titles = vec![MenuTitle::new("Filter", |ui| {
            Menu::submenu_row(ui, "Blur", |ui, _| {
                MenuItem::new("Gaussian Blur").show(ui);
            });
        })];
        MenuBar::new("Main menu", titles).show(ui);
    });
    fixture.os(Os::Windows).settle();
    let filter = fixture.by_label("Filter").expect("the Filter title");
    fixture.click(&filter).settle();
    let root = overlay::top(fixture.ctx()).expect("the title menu");
    assert!(craft_ui::menu::bar::owns_popup(fixture.ctx(), root), "the bar owns its title menu");
    let blur = fixture.by_label("Blur").expect("the submenu row");
    fixture.frame(vec![pointer::moved(blur.center())]).advance(0.25).idle(1);
    let submenu = overlay::top(fixture.ctx()).expect("the open submenu");
    assert_ne!(submenu, root, "the submenu has its own layer");
    assert_eq!(overlay::entry(fixture.ctx(), submenu).expect("the submenu layer").parent, Some(root));
    assert!(craft_ui::menu::bar::owns_popup(fixture.ctx(), submenu), "the bar owns the submenu");
    assert!(craft_ui::menu::bar::owns_popup(fixture.ctx(), root), "the title menu is still owned");
    fixture.key(Key::Escape, Modifiers::NONE).settle();
    fixture.key(Key::Escape, Modifiers::NONE).settle();
    assert!(!craft_ui::menu::bar::is_open(fixture.ctx()), "both menus close");
    assert!(!craft_ui::menu::bar::owns_popup(fixture.ctx(), root), "a closed title menu is no longer owned");
    assert!(!craft_ui::menu::bar::owns_popup(fixture.ctx(), submenu), "a closed submenu is no longer owned");
}

/// A separate popup or modal keeps its own identity even while a menu bar reports an open menu.
#[trial]
fn menu_bar_popup_ownership_excludes_another_layer() {
    use craft_ui::buttons::Button;
    use craft_ui::contract::{Bind, Overlay, ShowContainer as _};
    use craft_ui::popover::Popover;
    use craft_ui::runtime::overlay::{self, Rank};

    for modal in [false, true] {
        let show_menu = Rc::new(Cell::new(false));
        let request = show_menu.clone();
        let mut fixture = Fixture::new(move |ui| {
            let titles = vec![MenuTitle::new("Edit", |ui| {
                MenuItem::new("Paste").show(ui);
            })];
            let bar = MenuBar::new("Main menu", titles);
            let bar = if request.get() { bar.open_menu(0) } else { bar };
            bar.show(ui);
            let popup = Popover::new("Independent layer", Bind::given(true)).at_point(egui::pos2(300.0, 100.0));
            let popup = if modal { popup.overlay(|_| Overlay::dialog()) } else { popup };
            popup.show(ui, |ui, _| {
                Button::new("Independent control").show(ui);
            });
        });
        fixture.os(Os::Windows).settle();
        let other = overlay::top(fixture.ctx()).expect("the independent layer opens first");
        let rank = overlay::entry(fixture.ctx(), other).expect("the independent layer").rank;
        assert_eq!(rank == Rank::Popup, !modal);
        show_menu.set(true);
        fixture.settle();
        assert!(craft_ui::menu::bar::is_open(fixture.ctx()), "the requested bar menu is open");
        assert!(overlay::entry(fixture.ctx(), other).is_some_and(|entry| !entry.exiting), "the independent layer remains open");
        assert!(!craft_ui::menu::bar::owns_popup(fixture.ctx(), other), "the independent layer does not belong to the bar");
    }
}
/// craft-libs #9046: an entry's label is the text its menu row shows, not menu markup, so a help result paints and
/// names an `&` in it as written and takes no letter from it. Read as markup, the `&` was dropped and marked the
/// letter after it.
#[trial]
fn a_help_result_shows_the_ampersand_of_its_entrys_label() {
    let mut fixture = Fixture::new(|ui| {
        let titles = vec![MenuTitle::new("&Help", |ui| {
            MenuItem::new("&About").show(ui);
        })];
        let help = || vec![HelpEntry::new(EditCommands::Cut, "R&D Notes").with_path(["Edit"])];
        MenuBar::new("Main menu", titles).help(MenuHelp::new(0, &help)).show(ui);
    });
    fixture.os(Os::Linux);
    fixture.settle();
    let help = fixture.by_label("Help").expect("the Help title");
    fixture.click(&help);
    fixture.settle();
    let search = fixture.by_label("Search menus").expect("the search field");
    fixture.click(&search);
    fixture.type_text("notes");
    fixture.settle();
    assert!(fixture.texts().iter().any(|run| run.text == "R&D Notes"), "the result paints its `&`: {:?}", fixture.texts());
    let notes = fixture.by_label("R&D Notes").expect("the result is named with its `&`");
    assert_ne!(fixture.tree().access_key_of(notes.node), Some('D'), "the `&` marks no letter");
}

/// A keyed title's key names that title's node: a click on it opens its own menu. A title given a hint carries it,
/// and one without none.
#[trial]
fn a_keyed_title_names_the_title_that_opens_its_menu() {
    let mut fixture = Fixture::new(|ui| {
        let titles = vec![
            MenuTitle::new("&File", |ui| {
                MenuItem::new("&New").show(ui);
            })
            .automation_key("menu.File"),
            MenuTitle::new("&Edit", |ui| {
                MenuItem::new("Cu&t").show(ui);
            })
            .automation_key("menu.Edit")
            .hint("Cut, copy and paste"),
        ];
        MenuBar::new("Main menu", titles).show(ui);
    });
    fixture.os(Os::Linux);
    fixture.settle();
    let nodes = fixture.tree().find_key("menu.Edit");
    assert_eq!(nodes.len(), 1, "the key names one title");
    assert!(fixture.tree().hinted(nodes[0]), "the hinted title carries its hint");
    let file = fixture.tree().find_key("menu.File");
    assert!(file.first().is_some_and(|node| !fixture.tree().hinted(*node)), "a title with no hint has none");
    let edit = fixture.target(nodes[0]).expect("the title has bounds");
    fixture.click_at(edit.center());
    fixture.settle();
    assert!(fixture.by_label("Cut").is_some() && fixture.by_label("New").is_none(), "the keyed title opened its own menu");
}

/// A move from the menu body directly onto another title switches on that very frame.
#[trial]
fn a_pointer_moves_from_an_open_menu_to_another_title_in_one_event() {
    use craft_ui::testing::pointer;

    let mut rig = rig(Direction::Ltr);
    rig.fixture.os(Os::Windows).settle();
    let file = rig.fixture.by_label("File").expect("the File title");
    let edit = rig.fixture.by_label("Edit").expect("the Edit title");
    rig.fixture.click(&file);
    rig.fixture.settle();
    let save = rig.fixture.by_label("Save").expect("the File menu's Save row");
    rig.fixture.frame(vec![pointer::moved(save.center())]).settle();
    assert!(rig.open("Save") && !rig.open("Cut"), "the pointer in File leaves File open");
    rig.fixture.frame(vec![pointer::moved(edit.center())]);
    assert!(rig.open("Cut") && !rig.open("Save"), "one move onto Edit switches from File to Edit");
}

/// A pointer left on Edit does not steal a menu opened with the keyboard.
#[trial]
fn a_stationary_pointer_does_not_switch_a_menu_opened_from_the_keyboard() {
    use craft_ui::testing::pointer;

    let mut rig = rig(Direction::Ltr);
    rig.fixture.os(Os::Windows).settle();
    let edit = rig.fixture.by_label("Edit").expect("the Edit title");
    rig.fixture.frame(vec![pointer::moved(edit.center())]).settle();
    rig.fixture.key(Key::F, Modifiers::ALT).settle();
    assert!(rig.open("Save") && !rig.open("Cut"), "Alt+F leaves File open while the pointer rests on Edit");
}

/// A menu a title click opened takes the letter a row marks: the row runs and the run closes the menu.
#[trial]
fn a_letter_runs_the_row_it_marks_in_a_menu_a_title_click_opened() {
    use std::cell::Cell;
    use std::rc::Rc;
    let saved = Rc::new(Cell::new(0));
    let seen = saved.clone();
    let mut fixture = Fixture::new(move |ui| {
        let titles = vec![MenuTitle::new("&File", |ui| {
            MenuItem::new("&New").show(ui);
            if MenuItem::new("&Save").show(ui).ran {
                seen.set(seen.get() + 1);
            }
        })];
        MenuBar::new("Main menu", titles).show(ui);
    });
    fixture.os(Os::Linux);
    fixture.settle();
    let file = fixture.by_label("File").expect("the File title");
    fixture.click(&file);
    fixture.settle();
    assert!(fixture.by_label("Save").is_some(), "File is open");
    fixture.type_key(Key::S, "s");
    fixture.settle();
    assert_eq!(saved.get(), 1, "the letter runs the row it marks");
    assert!(fixture.by_label("Save").is_none(), "and the run closes the menu");
}

/// A held letter flips the marked row it names once, in a menu that stays open; a row that is not marked runs again at
/// each repeat.
#[trial]
fn a_held_letter_flips_a_marked_row_once_and_keeps_running_a_plain_one() {
    use craft_ui::testing::focus::key_release;
    use craft_ui::testing::input::{key_press, key_repeat, text};

    for marked in [true, false] {
        let (flips, steps) = (Rc::new(Cell::new(0)), Rc::new(Cell::new(0)));
        let (flipped, stepped) = (Rc::clone(&flips), Rc::clone(&steps));
        let mut fixture = Fixture::new(move |ui| {
            let titles = vec![MenuTitle::new("&View", |ui| {
                if MenuItem::new("&Zoom In").keep_open(true).show(ui).ran {
                    stepped.set(stepped.get() + 1);
                }
                if MenuItem::new("&Grid").check(flipped.get() % 2 == 1).keep_open(true).show(ui).ran {
                    flipped.set(flipped.get() + 1);
                }
            })];
            MenuBar::new("Main menu", titles).show(ui);
        });
        fixture.os(Os::Linux).settle();
        let view = fixture.by_label("View").expect("the View title");
        fixture.click(&view).settle();
        assert!(fixture.by_label("Grid").is_some(), "View is open");
        let mut hold = |key, letter| {
            let repeat = if marked { key_repeat(key, Modifiers::NONE) } else { key_press(key, Modifiers::NONE) };
            fixture.frame(vec![key_press(key, Modifiers::NONE), text(letter)]);
            for _ in 0..3 {
                fixture.frame(vec![repeat.clone(), text(letter)]);
            }
            fixture.frame(vec![key_release(key, Modifiers::NONE)]).settle();
        };
        hold(Key::G, "g");
        assert_eq!(flips.get(), 1, "the held letter flips the marked row once, repeats marked: {marked}");
        hold(Key::G, "g");
        assert_eq!(flips.get(), 2, "the next press flips it again");
        hold(Key::Z, "z");
        assert!(steps.get() > 1, "the repeats run the plain row again: {}", steps.get());
        assert!(fixture.by_label("Grid").is_some(), "the menu stays open");

        // A press of one letter in the pass of a repeat of another runs its row.
        let before = steps.get();
        let repeat = if marked { key_repeat(Key::G, Modifiers::NONE) } else { key_press(Key::G, Modifiers::NONE) };
        fixture.frame(vec![key_press(Key::G, Modifiers::NONE), text("g")]);
        fixture.frame(vec![key_press(Key::Z, Modifiers::NONE), text("z"), repeat, text("g")]).settle();
        assert_eq!((flips.get(), steps.get()), (3, before + 1), "the press runs its row and the repeat flips nothing");
    }
}

/// A letter's row goes away in the pass of its press, and a row with the same letter takes its place while the key is
/// held: the repeats run the new row, though no row took the press.
#[trial]
fn a_held_letter_runs_the_row_that_replaced_the_one_it_named() {
    use craft_ui::testing::input::{key_press, key_repeat, text};

    let (replaced, steps) = (Rc::new(Cell::new(false)), Rc::new(Cell::new(0)));
    let (shown, stepped) = (Rc::clone(&replaced), Rc::clone(&steps));
    let mut fixture = Fixture::new(move |ui| {
        let titles = vec![MenuTitle::new("&View", |ui| {
            MenuItem::new("&Zoom In").keep_open(true).show(ui);
            if !shown.get() {
                MenuItem::new("&Grid").id_salt("grid").keep_open(true).show(ui);
            } else if MenuItem::new("&Go On").id_salt("go on").keep_open(true).show(ui).ran {
                stepped.set(stepped.get() + 1);
            }
        })];
        MenuBar::new("Main menu", titles).show(ui);
    });
    fixture.os(Os::Linux).settle();
    let view = fixture.by_label("View").expect("the View title");
    fixture.click(&view).settle();
    assert!(fixture.by_label("Grid").is_some(), "View is open");

    replaced.set(true);
    fixture.frame(vec![key_press(Key::G, Modifiers::NONE), text("g")]);
    let before = steps.get();
    for _ in 0..3 {
        fixture.frame(vec![key_repeat(Key::G, Modifiers::NONE), text("g")]);
    }
    fixture.settle();
    assert!(fixture.by_label("Go On").is_some(), "the menu stays open");
    assert!(steps.get() > before, "the repeats run the row that has the letter now: {} after {before}", steps.get());
}

/// In a menu whose letters move the focus, a press of one letter goes ahead of a repeat of another in the same pass,
/// whichever of the two rows comes first.
#[trial]
fn a_letter_moves_the_focus_ahead_of_a_held_letters_repeat() {
    use craft_ui::buttons::Button;
    use craft_ui::contract::{ShowContainer as _, Trigger};
    use craft_ui::menu::Menu;
    use craft_ui::testing::input::{key_press, key_repeat, text};

    const ROWS: [(Key, &str); 2] = [(Key::G, "g"), (Key::Z, "z")];
    for held in [0, 1] {
        let ids = Rc::new(Cell::new([Id::NULL; 2]));
        let seen = Rc::clone(&ids);
        let mut fixture = Fixture::new(move |ui| {
            let opener = Button::new("Show").show(ui);
            Menu::new("Show menu").focus_mnemonics(true).opened_by(&opener, Trigger::Click).show(ui, |ui, _| {
                seen.set(["&Grid", "&Zoom In"].map(|label| MenuItem::new(label).show(ui).response.id));
            });
        });
        fixture.os(Os::Linux).settle();
        let opener = fixture.by_label("Show").expect("the opener");
        fixture.click(&opener).settle();
        let focused = |fixture: &Fixture| fixture.focused_stop().map(|(id, _)| id);

        let ((held_key, held_text), (key, letter)) = (ROWS[held], ROWS[1 - held]);
        fixture.frame(vec![key_press(held_key, Modifiers::NONE), text(held_text)]).settle();
        assert_eq!(focused(&fixture), Some(ids.get()[held]), "the letter {held_text} moves the focus to its row");
        let repeat = key_repeat(held_key, Modifiers::NONE);
        fixture.frame(vec![key_press(key, Modifiers::NONE), text(letter), repeat, text(held_text)]).settle();
        assert_eq!(focused(&fixture), Some(ids.get()[1 - held]), "the press of {letter} moves it on, past the repeat of {held_text}");
    }
}

/// The output's `natural` is the width of every title side by side: the titles' width in a room that holds them all, and
/// the same width in a room that folds some into "…", where the drawn titles are narrower.
#[trial]
fn the_output_reports_the_width_every_title_takes_in_any_room() {
    use std::cell::Cell;
    use std::rc::Rc;
    let seen = Rc::new(Cell::new([(0.0, 0.0); 2]));
    let out = Rc::clone(&seen);
    let mut fixture = Fixture::new(move |ui| {
        let titles = || {
            ["&File", "&Edit", "&Image", "&Layer", "&Select", "&View", "&Window", "&Help"]
                .into_iter()
                .map(|title| {
                    MenuTitle::new(title, |ui: &mut egui::Ui| {
                        MenuItem::new("&New").show(ui);
                    })
                })
                .collect::<Vec<_>>()
        };
        let top = ui.max_rect().left_top();
        let wide = MenuBar::new("Wide menu", titles()).show_at(ui, egui::Rect::from_min_size(top, egui::vec2(800.0, 24.0)));
        let below = top + egui::vec2(0.0, 40.0);
        let narrow = MenuBar::new("Narrow menu", titles()).show_at(ui, egui::Rect::from_min_size(below, egui::vec2(120.0, 24.0)));
        out.set([(wide.natural, wide.titles.width()), (narrow.natural, narrow.titles.width())]);
    });
    fixture.os(Os::Linux);
    fixture.settle();
    let [(wide, wide_titles), (narrow, narrow_titles)] = seen.get();
    assert!(wide > 0.0, "the bar reports a width");
    assert!((wide - wide_titles).abs() < 0.5, "with room for every title the natural width {wide} is the titles' width {wide_titles}");
    assert!((narrow - wide).abs() < 0.5, "a narrow bar reports the same natural width {narrow} as a wide one {wide}");
    assert!(narrow_titles < narrow, "a narrow bar draws titles {narrow_titles} narrower than its natural width {narrow}");
}

/// A change of title typography must resize both the painted label and its accessible target.
/// Tightening the padding leaves the larger text intact.
#[trial]
fn title_type_and_padding_size_the_hit_target_and_the_painted_label_together() {
    use craft_ui::menu::{MenuTitlePad, MenuTitleRole};
    use craft_ui::style::TypeRole;

    let mut fixture = Fixture::new(|ui| {
        let titles = vec![MenuTitle::new("&Window", |ui| {
            MenuItem::new("Minimize").show(ui);
        })];
        MenuBar::new("Main menu", titles).show(ui);
    });
    let widths = |fixture: &Fixture| {
        let hit = fixture.by_label("Window").expect("the accessible title").rect;
        let text = fixture.texts().iter().find(|run| run.text == "Window" && !run.elided).expect("the whole title");
        assert!(hit.contains(text.rect.center()), "the label lies in the title target");
        (hit.width(), text.rect.width())
    };

    fixture.os(Os::Linux).root_value(MenuTitlePad::Control).settle();
    let (normal, label) = widths(&fixture);
    fixture.root_value(MenuTitleRole::new(TypeRole::Title)).settle();
    let (large, title) = widths(&fixture);
    assert!(title > label && large > normal, "the title role enlarges the text and the target");
    fixture.root_value(MenuTitlePad::Compact).settle();
    let (compact, same_title) = widths(&fixture);
    assert!(compact < large && (same_title - title).abs() < 0.5, "compact padding saves space around the same text");

    let window = fixture.by_label("Window").expect("the compact title");
    fixture.click(&window).settle();
    assert!(fixture.by_label("Minimize").is_some(), "the compact title opens its menu");
}

/// A short menu in a packed bar remains an accessible button even beside a much wider title.
#[trial]
fn dense_menu_titles_keep_a_square_target_for_short_names() {
    use craft_ui::menu::MenuTitlePad;

    let mut fixture = Fixture::new(|ui| {
        let titles = ["X", "Window"]
            .into_iter()
            .map(|title| {
                MenuTitle::new(title, |ui| {
                    MenuItem::new("Open").show(ui);
                })
            })
            .collect();
        MenuBar::new("Main menu", titles).show(ui);
    });
    fixture.os(Os::Linux).root_value(MenuTitlePad::Compact).settle();
    let compact = fixture.by_label("Window").expect("compact title").rect;
    fixture.root_value(MenuTitlePad::Dense).settle();
    let dense = fixture.by_label("Window").expect("dense title").rect;
    let short = fixture.by_label("X").expect("short title");
    assert!(dense.width() < compact.width() && dense.height() == compact.height());
    assert!(short.rect.width() >= short.rect.height() && short.rect.right() <= dense.left());
    fixture.click(&short).settle();
    assert!(fixture.by_label("Open").is_some());
}

/// Alt draws a title's mnemonic as a separately styled text span. That span must fit in the same measured title
/// width; otherwise a title that exactly fits with Alt up is elided while its access key is shown.
#[trial]
fn alt_mnemonics_do_not_elide_a_boundary_fit_title_or_change_overflow() {
    let width = Rc::new(Cell::new(800.0));
    let width_seen = Rc::clone(&width);
    let natural = Rc::new(Cell::new(0.0));
    let natural_seen = Rc::clone(&natural);
    let button = Rc::new(Cell::new(None));
    let button_seen = Rc::clone(&button);
    let mut fixture = Fixture::new(move |ui| {
        let top = ui.max_rect().left_top();
        ui.add_space(60.0);
        button_seen.set(Some(craft_ui::buttons::Button::new("Layer").show(ui).response.id));
        let titles = vec![MenuTitle::new("File", |_| {}), MenuTitle::new("Type", |_| {}).mnemonic('y'), MenuTitle::new("Window", |_| {})];
        let output = MenuBar::new("Main menu", titles).show_at(ui, egui::Rect::from_min_size(top, egui::vec2(width_seen.get(), 24.0)));
        natural_seen.set(output.natural);
    });
    fixture.os(Os::Linux);
    fixture.room(egui::vec2(800.0, 180.0)).settle();

    let all_titles_width = natural.get();
    width.set(all_titles_width);
    fixture.frame(Vec::new()).settle();
    let shown_whole = |fixture: &Fixture| fixture.texts().iter().any(|text| text.text == "Type" && !text.elided);
    assert!(shown_whole(&fixture), "the title fits at its measured natural width without Alt");

    // The bar gives the keyboard back to the widget that had it before the lone Alt.
    focus_layer(&mut fixture, button.get().expect("the button ran"));
    fixture.hold(Modifiers::ALT).settle();
    assert!(shown_whole(&fixture), "the underlined mnemonic does not make the boundary-fit title elide");
    assert!(underlines_text(&fixture.frame_shapes()), "Alt still underlines the mnemonic");
    assert_eq!(fixture.by_label("Type").and_then(|node| fixture.tree().access_key_of(node.node)), Some('Y'));
    assert!((natural.get() - all_titles_width).abs() < 0.5, "Alt does not change the natural title widths");

    fixture.hold(Modifiers::NONE).settle();
    assert!(shown_whole(&fixture), "releasing Alt keeps the title whole");
    assert!(underlines_text(&fixture.frame_shapes()), "the lone Alt focuses the bar, so its mnemonic stays underlined");
    leave_bar(&mut fixture, button.get().expect("the button ran"));
    assert!(!underlines_text(&fixture.frame_shapes()), "leaving the focused bar removes the mnemonic underline");

    width.set(all_titles_width * 0.55);
    fixture.frame(Vec::new()).settle();
    assert!(fixture.by_label("Type").is_none(), "a title that no longer fits moves to the overflow menu");
    assert!(fixture.by_label("…").is_some() || fixture.by_label("Menu").is_some(), "the bar shows its overflow menu");
    fixture.hold(Modifiers::ALT).settle();
    assert!(fixture.by_label("Type").is_none(), "Alt does not pull an overflowing title back into the bar");
    assert!(fixture.by_label("…").is_some() || fixture.by_label("Menu").is_some(), "overflow remains visible while Alt is held");
}

/// The pass a pointer move over a menu's rows runs paints the row under the pointer as the active row and no other,
/// entering the window or moving down or up, at 1x and at a fractional scale. The two frames egui runs after any
/// frame with input change nothing, and then the menu asks for none.
#[trial]
fn a_pointer_move_over_menu_rows_lights_the_row_under_it_in_that_frame() {
    use craft_behavior::MotionMode;
    use craft_ui::runtime::env::Scale;
    use craft_ui::testing::pointer;
    use std::cell::RefCell;
    use std::collections::HashMap;
    use std::rc::Rc;
    const ROWS: usize = 8;
    let names: Vec<String> = (1..=ROWS).map(|at| format!("Item {at:02}")).collect();
    for scale in [1.0, 1.5] {
        let lit: Rc<RefCell<HashMap<String, bool>>> = Rc::default();
        let seen = lit.clone();
        let rows = names.clone();
        let mut fixture = Fixture::new(move |ui| {
            let seen = seen.clone();
            let rows = rows.clone();
            let titles = vec![MenuTitle::new("&File", move |ui| {
                for name in &rows {
                    let active = MenuItem::new(name.clone()).show(ui).active;
                    // The last run of the frame is the one that paints.
                    seen.borrow_mut().insert(name.clone(), active);
                }
            })];
            MenuBar::new("Main menu", titles).show(ui);
        });
        fixture.os(Os::Linux);
        fixture.room(egui::vec2(480.0, 320.0)).scale(Scale::new(scale)).motion(MotionMode::Off).settle();
        let file = fixture.by_label("File").expect("the File title");
        fixture.click(&file);
        fixture.settle();
        let shown: Vec<(String, egui::Pos2)> =
            names.iter().map(|name| (name.clone(), fixture.by_label(name).expect("the File menu shows every row").center())).collect();
        fixture.frame(vec![pointer::gone()]);
        let downward = shown.iter();
        let upward = shown.iter().rev().skip(1);
        for (name, center) in downward.chain(upward) {
            lit.borrow_mut().clear();
            fixture.frame(vec![pointer::moved(*center)]);
            let active: Vec<String> = lit.borrow().iter().filter(|(_, on)| **on).map(|(row, _)| row.clone()).collect();
            assert_eq!(active, vec![name.clone()], "at {scale}x the move frame onto {name} lights it and no other row");
            // egui repaints twice for a frame with input; the menu asks for nothing beyond that.
            for _ in 0..2 {
                lit.borrow_mut().clear();
                fixture.frame(Vec::new());
                assert_eq!(lit.borrow().get(name), Some(&true), "at {scale}x {name} stays lit with the pointer at rest");
            }
            assert!(!fixture.repaint_requested(), "at {scale}x a pointer at rest on {name} asks for no frame");
        }
    }
}

/// Repeated moves cannot replace keyboard selection, even in the key's frame. Entry at the old position and
/// genuine movement still take over, while movement onto a disabled row leaves the selection alone.
#[trial]
fn repeated_pointer_positions_preserve_the_keyboard_menu_row() {
    use craft_behavior::MotionMode;
    use craft_ui::contract::Props as _;
    use craft_ui::runtime::env::Scale;
    use craft_ui::testing::pointer;
    use std::cell::RefCell;
    use std::collections::HashMap;
    for scale in [1.0, 1.5] {
        for same_frame in [false, true] {
            let lit = Rc::new(RefCell::new(HashMap::new()));
            let seen = lit.clone();
            let mut fixture = Fixture::new(move |ui| {
                let seen = seen.clone();
                MenuBar::new(
                    "Main menu",
                    vec![MenuTitle::new("&File", move |ui| {
                        for (name, enabled) in [("Alpha", true), ("Bravo", true), ("Disabled", false)] {
                            let row = MenuItem::new(name).enabled(enabled).show(ui);
                            seen.borrow_mut().insert(name, (row.active, row.response.id));
                        }
                    })],
                )
                .show(ui);
            });
            fixture.os(Os::Linux);
            fixture.scale(Scale::new(scale)).motion(MotionMode::Off).settle();
            let file = fixture.by_label("File").expect("the File title");
            fixture.click(&file);
            fixture.settle();
            let alpha = fixture.by_label("Alpha").expect("Alpha").center();
            let bravo = fixture.by_label("Bravo").expect("Bravo").center();
            let disabled = fixture.by_label("Disabled").expect("Disabled").center();
            let active = || {
                let rows = lit.borrow();
                rows.iter().filter(|(_, (on, _))| *on).map(|(name, _)| *name).collect::<Vec<_>>()
            };
            fixture.frame(vec![pointer::moved(alpha)]);
            assert_eq!(active(), ["Alpha"]);
            let down = egui::Event::Key { key: Key::ArrowDown, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE };
            let mut events = Vec::new();
            if same_frame {
                events.push(down);
            } else {
                fixture.frame(vec![down]);
            }
            events.push(pointer::moved(alpha));
            fixture.frame(events);
            assert_eq!(active(), ["Bravo"], "a repeated position preserves the keyboard row at {scale}x, same frame {same_frame}");
            assert_eq!(fixture.focused_stop().map(|(id, _)| id), Some(lit.borrow()["Bravo"].1), "keyboard focus follows the row");
            fixture.frame(Vec::new());
            assert_eq!(active(), ["Bravo"], "idle input preserves the row");
            fixture.frame(vec![pointer::gone(), pointer::moved(alpha)]);
            assert_eq!(active(), ["Alpha"], "entry at the old position takes over");
            fixture.frame(vec![pointer::moved(bravo)]);
            assert_eq!(active(), ["Bravo"], "a changed position takes over");
            fixture.frame(vec![pointer::moved(disabled)]);
            assert_eq!(active(), ["Bravo"], "a disabled row cannot take over");
        }
    }
}

/// A help search over built entries builds them only in a pass that shows the Help menu: a bar whose menus stay closed
/// never runs the builder, an open File menu doesn't either, and the open Help menu searches what it built.
#[trial]
fn built_help_entries_are_collected_only_while_the_help_menu_shows() {
    use std::cell::Cell;
    use std::rc::Rc;
    let builds = Rc::new(Cell::new(0u32));
    let counted = builds.clone();
    let mut fixture = Fixture::new(move |ui| {
        let titles = vec![
            MenuTitle::new("&File", |ui| {
                MenuItem::new("&New").show(ui);
            }),
            MenuTitle::new("&Help", |ui| {
                MenuItem::new("&About").show(ui);
            }),
        ];
        let counted = counted.clone();
        let build = move || {
            counted.set(counted.get() + 1);
            entries()
        };
        MenuBar::new("Main menu", titles).help(MenuHelp::new(1, &build)).show(ui);
    });
    fixture.os(Os::Linux);
    fixture.settle();
    fixture.settle();
    assert_eq!(builds.get(), 0, "closed menus build nothing");

    let file = fixture.by_label("File").expect("the File title");
    fixture.click(&file);
    fixture.settle();
    assert!(fixture.by_label("New").is_some(), "File is open");
    assert_eq!(builds.get(), 0, "another open menu builds nothing");
    fixture.key(Key::Escape, Modifiers::NONE);
    fixture.settle();

    let help = fixture.by_label("Help").expect("the Help title");
    fixture.click(&help);
    fixture.settle();
    assert!(builds.get() > 0, "the open Help menu builds its entries");
    let search = fixture.by_label("Search menus").expect("the search field");
    fixture.click(&search);
    fixture.type_text("duplic");
    fixture.settle();
    assert!(fixture.by_label("Copy").is_some(), "the search finds a built entry by its English label");
}

/// The level keeps its letters between passes and assigns them again when the rows' labels change: a row that read
/// Save when the menu last opened and reads Open now takes O, so typing O runs it.
#[trial]
fn a_row_whose_label_changed_since_the_menu_last_opened_takes_its_new_letter() {
    use std::cell::Cell;
    use std::rc::Rc;
    let renamed = Rc::new(Cell::new(false));
    let runs = Rc::new(Cell::new(0));
    let (label, ran) = (renamed.clone(), runs.clone());
    let mut fixture = Fixture::new(move |ui| {
        let (label, ran) = (label.clone(), ran.clone());
        let titles = vec![MenuTitle::new("&File", move |ui| {
            MenuItem::new("Alpha").show(ui);
            MenuItem::new("Beta").show(ui);
            if MenuItem::new(if label.get() { "Open" } else { "Save" }).show(ui).ran {
                ran.set(ran.get() + 1);
            }
        })];
        MenuBar::new("Main menu", titles).show(ui);
    });
    fixture.os(Os::Linux);
    fixture.settle();
    let file = fixture.by_label("File").expect("the File title");
    fixture.click(&file);
    fixture.settle();
    assert!(fixture.by_label("Save").is_some(), "File is open");
    fixture.key(Key::Escape, Modifiers::NONE);
    fixture.settle();
    assert!(fixture.by_label("Save").is_none(), "File is closed");

    renamed.set(true);
    let file = fixture.by_label("File").expect("the File title");
    fixture.click(&file);
    fixture.settle();
    assert!(fixture.by_label("Open").is_some(), "File is open again, the row reads Open");
    fixture.type_key(Key::O, "o");
    fixture.settle();
    assert_eq!(runs.get(), 1, "O runs the row that reads Open");
}

/// A view of a menu bar with a File menu.
#[derive(craft_ui::contract::MemoProps)]
struct MainMenu {}

fn main_menu(_: &mut MainMenu, ui: &mut egui::Ui) {
    let titles = vec![MenuTitle::new("&File", |ui| {
        MenuItem::new("&New").show(ui);
    })];
    MenuBar::new("Main menu", titles).show(ui);
}

/// A menu bar in a memoized view still takes its keys while the view replays its last run: F10 takes the focus to the
/// bar, and Alt with a title's marked letter opens that menu.
#[trial]
fn a_settled_menu_bar_takes_its_mnemonics_and_f10() {
    use craft_ui::contract::MemoView;
    use craft_ui::testing::{MemoRun, last_frame_memo_runs};
    let mut fixture = Fixture::new(|ui| {
        MemoView::new("title", MainMenu {}, main_menu).show(ui);
    });
    fixture.os(Os::Linux);
    fixture.settle().idle(2);
    assert!(fixture.focused_stop().is_none(), "nothing holds the focus at the start");
    let runs = last_frame_memo_runs(fixture.ctx());
    assert!(runs.iter().all(|(_, _, run)| *run == MemoRun::Replayed) && !runs.is_empty(), "the bar's view replays: {runs:?}");
    fixture.key(Key::F10, Modifiers::NONE);
    fixture.settle();
    assert!(fixture.focused_stop().is_some(), "F10 takes the focus to the bar");
    fixture.key(Key::Escape, Modifiers::NONE);
    fixture.settle().idle(2);
    fixture.key(Key::F, Modifiers::ALT);
    fixture.settle();
    assert!(fixture.by_label("New").is_some(), "Alt+F opens File");
}

/// Over an empty document area a bar that F10 focused from nothing lets go of the keyboard on Escape and on F10, so the
/// next Tab is the window's again. In a window that declares none the title keeps it.
#[trial]
fn a_bar_over_an_empty_document_area_lets_go_of_the_keyboard() {
    use craft_ui::runtime::focus::host_empty_canvas;
    for (empty, key) in [(true, Key::Escape), (true, Key::F10), (false, Key::Escape)] {
        let mut fixture = Fixture::new(move |ui| {
            main_menu(&mut MainMenu {}, ui);
            if empty {
                host_empty_canvas(ui.ctx());
            }
        });
        fixture.os(Os::Linux);
        fixture.settle();
        fixture.key(Key::F10, Modifiers::NONE);
        fixture.settle();
        assert!(fixture.focused_stop().is_some(), "F10 takes the focus to the bar");
        fixture.key(key, Modifiers::NONE);
        fixture.settle();
        assert_eq!(fixture.focused_stop().is_none(), empty, "empty {empty}, {key:?}");
    }
}

/// A bar the focus reached by Tab keeps it on Escape over an empty document area: only a bar that took the keyboard
/// from nothing lets go of it.
#[trial]
fn a_bar_reached_by_tab_keeps_the_keyboard_over_an_empty_document_area() {
    use craft_ui::runtime::focus::host_empty_canvas;
    let mut fixture = Fixture::new(|ui| {
        main_menu(&mut MainMenu {}, ui);
        host_empty_canvas(ui.ctx());
    });
    fixture.os(Os::Linux);
    fixture.settle();
    fixture.key(Key::Tab, Modifiers::NONE);
    fixture.settle();
    assert!(fixture.focused_stop().is_some(), "Tab takes the focus to the bar");
    fixture.key(Key::Escape, Modifiers::NONE);
    fixture.settle();
    assert!(fixture.focused_stop().is_some(), "Escape leaves the title focused");
}

/// An Alt+letter the keymap binds to an enabled command runs that command and opens no menu, as a shortcut comes before
/// a mnemonic; without the binding the same chord opens the menu.
#[trial]
fn a_bound_alt_letter_runs_its_command_instead_of_the_mnemonic() {
    use craft_ui::runtime::commands::{AppCatalog, Binding, CommandDef, CommandInput, Scope};
    use craft_ui::runtime::frame::take_output;
    const RULERS: &str = "barTrial.rulers";
    let mut rig = rig(Direction::Ltr);
    let binding = Binding::parse("Alt+F").expect("the trial's chord parses");
    let catalog = AppCatalog::new(vec![CommandDef::new(RULERS, "Rulers", Scope::app()).with_default(binding)], 1).expect("the trial's catalog");
    rig.fixture.commands(CommandInput::new().catalog(catalog)).settle();
    take_output(rig.fixture.ctx());
    rig.fixture.key(Key::F, Modifiers::ALT);
    rig.fixture.settle();
    let fired: Vec<String> = take_output(rig.fixture.ctx()).fired.into_iter().map(|fired| fired.command.id).collect();
    assert_eq!(fired, [RULERS], "the bound Alt+F runs its command once");
    assert!(!rig.open("New"), "and does not also open File");

    rig.fixture.commands(CommandInput::new()).settle();
    rig.fixture.key(Key::F, Modifiers::ALT);
    rig.fixture.settle();
    assert!(rig.open("New"), "unbound, Alt+F opens File");
}

/// An Alt+letter that an enabled command the app runs itself (`Dispatch::App`) binds opens no menu: the press stays in
/// egui's input for the app's own key handling, as a shortcut comes before a mnemonic. While that command is disabled,
/// or with no such binding, the same chord opens the menu.
#[trial]
fn an_alt_letter_the_app_runs_itself_comes_before_the_mnemonic() {
    use craft_ui::runtime::commands::{AppCatalog, Binding, CommandDef, CommandInput, CommandState, Dispatch, Scope};
    use craft_ui::runtime::frame::take_output;
    const LOOP: &str = "barTrial.loopRecord";
    let pressed = Rc::new(Cell::new(false));
    let seen = Rc::clone(&pressed);
    let mut fixture = Fixture::new(move |ui| {
        let titles = vec![MenuTitle::new("&File", |ui| {
            MenuItem::new("&New").show(ui);
        })];
        MenuBar::new("Main menu", titles).show(ui);
        if ui.input(|input| input.key_pressed(Key::F) && input.modifiers.alt) {
            seen.set(true);
        }
    });
    fixture.os(Os::Linux).settle();
    let binding = Binding::parse("Alt+F").expect("the trial's chord parses");
    let def = CommandDef::new(LOOP, "Loop Record", Scope::app()).with_default(binding).with_dispatch(Dispatch::App);
    let catalog = AppCatalog::new(vec![def], 1).expect("the trial's catalog");
    fixture.commands(CommandInput::new().catalog(catalog)).settle();
    take_output(fixture.ctx());
    fixture.key(Key::F, Modifiers::ALT).settle();
    let fired: Vec<String> = take_output(fixture.ctx()).fired.into_iter().map(|fired| fired.command.id).collect();
    assert!(fired.is_empty(), "the board runs nothing for the app's command: {fired:?}");
    assert!(pressed.get(), "Alt+F stays in egui's input, which the app reads");
    assert!(fixture.by_label("New").is_none(), "and opens no menu");
    assert!(fixture.focused_stop().is_none(), "nor takes the focus to the bar");

    fixture.command_state(LOOP, CommandState::new().enabled(false)).settle();
    fixture.key(Key::F, Modifiers::ALT).settle();
    assert!(fixture.by_label("New").is_some(), "with the app's command disabled, Alt+F opens File");
}

/// A greyed row's letter is the open menu's too: it runs nothing, leaves the menu open and runs no shortcut the app binds
/// to the plain letter behind the menu (storytold/photocraft#20022). An enabled row's letter runs its row.
#[trial]
fn a_greyed_rows_letter_does_nothing_and_runs_no_shortcut_behind_the_menu() {
    use craft_ui::runtime::commands::{AppCatalog, Binding, CommandDef, CommandInput, Scope};
    use craft_ui::runtime::frame::take_output;
    const BRUSH: &str = "barTrial.brush";
    let ran = Rc::new(Cell::new(false));
    let seen = Rc::clone(&ran);
    let mut fixture = Fixture::new(move |ui| {
        let seen = Rc::clone(&seen);
        let titles = vec![MenuTitle::new("&File", move |ui| {
            MenuItem::new("&Background").enabled(false).show(ui);
            if MenuItem::new("&Close").show(ui).ran {
                seen.set(true);
            }
        })];
        MenuBar::new("Main menu", titles).show(ui);
    });
    fixture.os(Os::Linux).settle();
    let def = CommandDef::new(BRUSH, "Brush", Scope::app()).with_default(Binding::parse("B").expect("the trial's chord parses"));
    let catalog = AppCatalog::new(vec![def], 1).expect("the trial's catalog");
    fixture.commands(CommandInput::new().catalog(catalog)).settle();
    fixture.key(Key::F, Modifiers::ALT).settle();
    assert!(fixture.by_label("Background").is_some(), "Alt+F opens File");
    take_output(fixture.ctx());
    fixture.key(Key::B, Modifiers::NONE).settle();
    let fired: Vec<String> = take_output(fixture.ctx()).fired.into_iter().map(|fired| fired.command.id).collect();
    assert!(fired.is_empty(), "the greyed row's B runs no shortcut: {fired:?}");
    assert!(fixture.by_label("Background").is_some(), "and leaves File open");
    fixture.key(Key::C, Modifiers::NONE).settle();
    assert!(ran.get(), "the enabled row's C runs it");
}

/// A menu bar with File, and below it panel A (with a panel inside it) and the unrelated panel B, each holding one button.
/// Panel A binds an app-run Alt+F. Returns the fixture and the ids of the buttons in A, inside A and in B, once shown.
fn panel_rig() -> (Fixture, Rc<[Cell<Option<Id>>; 3]>) {
    use craft_ui::buttons::Button;
    use craft_ui::contract::ShowContainer as _;
    use craft_ui::layout_components::Stack;
    use craft_ui::runtime::commands::{AppCatalog, Binding, CommandDef, CommandInput, CommandScope, Dispatch};
    const PANEL_A: CommandScope = CommandScope::new("barTrial.panelA");
    const PANEL_B: CommandScope = CommandScope::new("barTrial.panelB");
    const LOOP: &str = "barTrial.panelLoop";

    let ids: Rc<[Cell<Option<Id>>; 3]> = Rc::new([Cell::new(None), Cell::new(None), Cell::new(None)]);
    let shown = Rc::clone(&ids);
    let mut fixture = Fixture::new(move |ui| {
        let titles = vec![MenuTitle::new("&File", |ui| {
            MenuItem::new("&New").show(ui);
        })];
        MenuBar::new("Main menu", titles).show(ui);
        Stack::new().command_scope(PANEL_A).show(ui, |ui, _| {
            shown[0].set(Some(Button::new("In A").show(ui).id));
            Stack::new().command_scope(CommandScope::new("barTrial.innerA")).show(ui, |ui, _| {
                shown[1].set(Some(Button::new("Inside A").show(ui).id));
            });
        });
        Stack::new().command_scope(PANEL_B).show(ui, |ui, _| {
            shown[2].set(Some(Button::new("In B").show(ui).id));
        });
    });
    fixture.os(Os::Linux).settle();
    let scope = PANEL_A.scope().expect("the trial's scope name is valid");
    let binding = Binding::parse("Alt+F").expect("the trial's chord parses");
    let def = CommandDef::new(LOOP, "Loop Record", scope).with_default(binding).with_dispatch(Dispatch::App);
    let catalog = AppCatalog::new(vec![def], 1).expect("the trial's catalog");
    fixture.commands(CommandInput::new().catalog(catalog)).settle();
    (fixture, ids)
}

/// Panel A binds an app-run Alt+F. With the focus in an unrelated panel B the binding does not apply, though panel
/// fallthrough would run a keymap command there, so Alt+F opens the File menu by its access key. With the focus in A, or
/// in a panel inside A, the key stays for the app and no menu opens.
#[trial]
fn an_app_run_alt_letter_of_a_panel_loses_to_the_access_key_outside_that_panel() {
    use craft_ui::runtime::focus::{FocusTarget, request};

    // The control that holds the focus (0 in A, 1 inside A, 2 in B), and whether File opened for Alt+F.
    let run = |index: usize| {
        let (mut fixture, ids) = panel_rig();
        let id = ids[index].get().expect("the control showed");
        request(fixture.ctx(), FocusTarget::Id(id));
        fixture.settle();
        let focused = fixture.ctx().memory(|memory| memory.focused()) == Some(id);
        fixture.key(Key::F, Modifiers::ALT).settle();
        (fixture.by_label("New").is_some(), focused)
    };

    let (opened, focused) = run(2);
    assert!(focused, "the control in B has the focus");
    assert!(opened, "in the unrelated panel B, Alt+F opens File by its access key");

    let (opened, focused) = run(0);
    assert!(focused, "the control in A has the focus");
    assert!(!opened, "in panel A, the app's Alt+F comes before the access key");

    let (opened, focused) = run(1);
    assert!(focused, "the control inside A has the focus");
    assert!(!opened, "in a panel inside A, the app's Alt+F comes before the access key");
}

/// The input hook runs before the pass that follows it, so it must read the focus the last pass ended with, not the one
/// that pass began with: a key pressed in the frame right after the pass that moved the focus belongs to the new panel.
#[trial]
fn an_app_run_alt_letter_follows_a_focus_move_the_last_pass_made() {
    use craft_ui::runtime::focus::{FocusTarget, request};

    // Focus starts in `from`, moves to `to` in one frame, and Alt+F comes in the next frame, with no settling between.
    let opened = |from: usize, to: usize| {
        let (mut fixture, ids) = panel_rig();
        request(fixture.ctx(), FocusTarget::Id(ids[from].get().expect("the control showed")));
        fixture.settle();
        request(fixture.ctx(), FocusTarget::Id(ids[to].get().expect("the control showed")));
        fixture.frame(Vec::new());
        fixture.key(Key::F, Modifiers::ALT).settle();
        fixture.by_label("New").is_some()
    };

    assert!(opened(0, 2), "the focus just left panel A for B: Alt+F opens File");
    assert!(!opened(2, 0), "the focus just left B for panel A: the app's Alt+F comes before the access key");
}

/// F10 takes the focus to the bar from the stop it held. A shortcut then belongs to the panel that stop is in, as it does with
/// the menus closed, so the app's Alt+F of that panel still comes before the access key, and that of an unrelated panel
/// does not.
#[trial]
fn an_app_run_alt_letter_of_the_panel_the_bar_took_the_focus_from_stays_the_apps() {
    use craft_ui::runtime::focus::{FocusTarget, request};

    // Focus starts in the control `index`, F10 takes it to the bar, and Alt+F comes after an idle pass.
    let opened = |index: usize| {
        let (mut fixture, ids) = panel_rig();
        request(fixture.ctx(), FocusTarget::Id(ids[index].get().expect("the control showed")));
        fixture.settle();
        fixture.key(Key::F10, Modifiers::NONE).settle();
        fixture.key(Key::F, Modifiers::ALT).settle();
        fixture.by_label("New").is_some()
    };

    assert!(!opened(0), "the bar took the focus from panel A: the app's Alt+F comes before the access key");
    assert!(opened(2), "the bar took the focus from the unrelated panel B: Alt+F opens File");
}

/// `MenuBarOutput::opened` is true in the one pass where a menu opened while none was open: a held menu, a switch from
/// one title to another and the passes a frame reruns report false.
#[trial]
fn a_bar_menu_opening_is_reported_once() {
    use std::cell::RefCell;
    use std::rc::Rc;
    let passes: Rc<RefCell<Vec<bool>>> = Rc::default();
    let seen = passes.clone();
    let mut fixture = Fixture::new(move |ui| {
        let titles = vec![
            MenuTitle::new("&File", |ui| {
                MenuItem::new("&New").show(ui);
            }),
            MenuTitle::new("&Edit", |ui| {
                MenuItem::new("&Undo").show(ui);
            }),
        ];
        let out = MenuBar::new("Main menu", titles).show(ui);
        seen.borrow_mut().push(out.opened);
    });
    fixture.os(Os::Linux);
    let reports = || {
        let count = passes.borrow().iter().filter(|opened| **opened).count();
        passes.borrow_mut().clear();
        count
    };
    fixture.settle();
    assert_eq!(reports(), 0, "a closed bar reports no opening");

    let file = fixture.by_label("File").expect("the File title");
    fixture.click(&file);
    fixture.settle();
    assert!(fixture.by_label("New").is_some(), "File is open");
    assert_eq!(reports(), 1, "the click that opened File reports once across every pass it ran");

    fixture.settle().idle(2);
    assert_eq!(reports(), 0, "a menu held open reports nothing");

    fixture.key(Key::E, Modifiers::ALT);
    fixture.settle();
    assert!(fixture.by_label("Undo").is_some() && fixture.by_label("New").is_none(), "Alt+E switches to Edit");
    assert_eq!(reports(), 0, "a switch from one open title to another reports nothing");

    fixture.key(Key::Escape, Modifiers::NONE);
    fixture.settle();
    assert!(fixture.by_label("Undo").is_none(), "Edit is closed");
    assert_eq!(reports(), 0, "closing reports nothing");

    let file = fixture.by_label("File").expect("the File title");
    fixture.click(&file);
    fixture.settle();
    assert_eq!(reports(), 1, "opening again reports once more");
}

/// A view beside the menu bar that reads nothing the menu changes.
#[derive(craft_ui::contract::MemoProps)]
struct Status {}

fn status(_: &mut Status, ui: &mut egui::Ui) {
    craft_ui::display::Text::new("Ready").show(ui);
}

#[trial]
fn switching_sibling_submenus_paints_only_the_new_submenu() {
    use craft_behavior::MotionMode;
    use craft_ui::contract::MemoView;
    use craft_ui::menu::Menu;
    use craft_ui::runtime::env::Scale;
    use craft_ui::testing::{MemoRun, last_frame_memo_runs, pointer};
    use egui::{Rect, Shape};

    fn row_has_fill(shapes: &[Shape], target: Rect) -> bool {
        shapes.iter().any(|shape| matches!(shape, Shape::Rect(row) if row.rect == target && row.fill.a() > 0))
    }

    for motion in [MotionMode::Full, MotionMode::Off] {
        let mut fixture = Fixture::new(move |ui| {
            MemoView::new("status", Status {}, status).show(ui);
            let titles = vec![MenuTitle::new("Filter", |ui| {
                Menu::submenu_row(ui, "Blur", |ui, _| {
                    MenuItem::new("Gaussian Blur").show(ui);
                    MenuItem::new("Motion Blur").show(ui);
                });
                Menu::submenu_row(ui, "Sharpen", |ui, _| {
                    MenuItem::new("Unsharp Mask").show(ui);
                });
            })];
            MenuBar::new("Main menu", titles).show(ui);
        });
        fixture.os(Os::Windows).room(egui::vec2(480.0, 320.0)).scale(Scale::new(1.25)).motion(motion).settle();
        let filter = fixture.by_label("Filter").expect("the Filter title");
        fixture.click(&filter).settle();
        let blur = fixture.by_label("Blur").expect("the Blur row");
        let sharpen = fixture.by_label("Sharpen").expect("the Sharpen row");
        fixture.frame(vec![pointer::moved(blur.center())]).advance(0.25).idle(1);
        assert!(fixture.texts().iter().any(|run| run.text == "Gaussian Blur"), "the first submenu starts open");

        for (next, previous, shown, hidden) in [(sharpen, blur, "Unsharp Mask", "Gaussian Blur"), (blur, sharpen, "Gaussian Blur", "Unsharp Mask")] {
            let shapes = fixture.frame_shapes_with(vec![pointer::moved(next.center())]);
            let ran =
                last_frame_memo_runs(fixture.ctx()).into_iter().filter(|(name, _, run)| name.contains("Status") && *run == MemoRun::Ran).count();
            assert_eq!(ran, 0, "switching submenus leaves an unrelated view replaying");
            let painted = |label: &str| fixture.texts().iter().any(|run| run.text == label);
            assert!(painted(shown), "the switch frame paints {shown}");
            assert!(!painted(hidden), "the switch frame no longer paints {hidden}");
            assert!(row_has_fill(&shapes, next.rect) && !row_has_fill(&shapes, previous.rect), "only the new parent row is highlighted");
            let child_surfaces = shapes.iter().filter(|shape| {
                matches!(shape, Shape::Rect(surface)
                    if surface.rect.left() >= next.rect.right() && surface.corner_radius != egui::CornerRadius::ZERO && surface.fill.a() == 255
                )
            });
            assert_eq!(child_surfaces.count(), 1, "only the new submenu surface is painted");
            fixture.advance(0.25).idle(1);
        }

        // Moving diagonally across Sharpen toward the open Blur menu keeps Blur open.
        let toward_blur = egui::pos2(sharpen.rect.right() - 2.0, sharpen.center().y);
        let crossed = fixture.frame_shapes_with(vec![pointer::moved(toward_blur)]);
        assert!(!fixture.texts().iter().any(|run| run.text == "Unsharp Mask"), "aiming into Blur does not switch menus");
        assert!(row_has_fill(&crossed, sharpen.rect), "the crossed sibling can light while aiming");
        let blur_item = fixture.by_label("Gaussian Blur").expect("the Blur submenu is still open");
        let entered = fixture.frame_shapes_with(vec![pointer::moved(blur_item.center())]);
        assert!(row_has_fill(&entered, blur.rect), "the open parent stays highlighted");
        assert!(!row_has_fill(&entered, sharpen.rect), "entering the submenu clears the crossed sibling's fill");
        fixture.advance(0.25);
        let idle = fixture.frame_shapes();
        assert!(row_has_fill(&idle, blur.rect) && !row_has_fill(&idle, sharpen.rect), "a stationary pointer keeps only the open parent lit");

        fixture.key(Key::Escape, Modifiers::NONE);
        assert_eq!(
            fixture.texts().iter().any(|run| run.text == "Gaussian Blur"),
            motion == MotionMode::Full,
            "ordinary dismissal follows the menu's inherited motion mode",
        );
        assert!(!fixture.texts().iter().any(|run| run.text == "Unsharp Mask"), "the replaced submenu stays closed");
        fixture.advance(0.25).idle(1);
        assert!(!fixture.texts().iter().any(|run| run.text == "Gaussian Blur"), "Escape finishes closing the submenu");
        assert!(fixture.by_label("Blur").is_some(), "Escape leaves the parent menu open");
    }
}

#[trial]
fn leaving_a_submenu_fades_its_text_with_its_surface() {
    use craft_behavior::MotionMode;
    use craft_ui::display::Divider;
    use craft_ui::menu::Menu;
    use craft_ui::runtime::env::Scale;
    use craft_ui::testing::pointer;
    use egui::Shape;
    use egui::epaint::{Mesh, TessellationOptions, Tessellator};

    let mut mismatched = Vec::new();
    let cases = [(MotionMode::Full, false), (MotionMode::Full, true), (MotionMode::Off, false), (MotionMode::Off, true)];
    for (motion, from_child) in cases {
        let mut fixture = Fixture::new(|ui| {
            let titles = vec![MenuTitle::new("File", |ui| {
                Menu::submenu_row(ui, "Open Recent", |ui, _| {
                    MenuItem::new("Preferences review.pdf").show(ui);
                    Divider::horizontal().show(ui);
                    MenuItem::new("Clear Recent Files").show(ui);
                });
                MenuItem::new("Pin folder to Home…").show(ui);
            })];
            MenuBar::new("Main menu", titles).show(ui);
        });
        fixture.os(Os::Windows).room(egui::vec2(480.0, 320.0)).scale(Scale::new(1.25)).motion(motion).settle();
        let file = fixture.by_label("File").expect("the File title");
        fixture.click(&file).settle();
        let recent = fixture.by_label("Open Recent").expect("the submenu row");
        let pin = fixture.by_label("Pin folder to Home…").expect("the plain row below it");
        fixture.frame(vec![pointer::moved(recent.center())]).advance(0.25).idle(1);
        let report = fixture.by_label("Preferences review.pdf").expect("the submenu is open");
        if from_child {
            fixture.frame(vec![pointer::moved(report.center())]);
        }
        let open_shapes = fixture.frame_shapes();
        let popup = open_shapes
            .iter()
            .find_map(|shape| match shape {
                Shape::Rect(surface)
                    if surface.rect.left() >= pin.rect.right()
                        && surface.rect.contains(report.center())
                        && surface.corner_radius != egui::CornerRadius::ZERO
                        && surface.blur_width == 0.0 =>
                {
                    Some(surface.rect)
                }
                _ => None,
            })
            .expect("the open submenu paints its surface");
        let paint = |shapes: &[Shape]| {
            let surface = shapes
                .iter()
                .filter_map(|shape| match shape {
                    Shape::Rect(surface)
                        if surface.rect.left() >= pin.rect.right()
                            && surface.rect.intersects(popup)
                            && surface.corner_radius != egui::CornerRadius::ZERO
                            && surface.blur_width == 0.0 =>
                    {
                        Some((surface.fill.a(), surface.rect))
                    }
                    _ => None,
                })
                .max_by_key(|(alpha, _)| *alpha)
                .unwrap_or((0, egui::Rect::NOTHING));
            let text = shapes
                .iter()
                .filter_map(|shape| match shape {
                    Shape::Text(text) if text.galley.text() == "Preferences review.pdf" => {
                        let mut mesh = Mesh::default();
                        let mut tessellator = Tessellator::new(text.galley.pixels_per_point, TessellationOptions::default(), [1, 1], Vec::new());
                        tessellator.tessellate_shape(shape.clone(), &mut mesh);
                        mesh.vertices.iter().map(|vertex| vertex.color.a()).max()
                    }
                    _ => None,
                })
                .max()
                .unwrap_or(0);
            (f32::from(surface.0), f32::from(text), surface.1)
        };
        let (open_surface, open_text, open_rect) = paint(&open_shapes);
        assert!(open_surface > 0.0 && open_text > 0.0, "the open submenu paints its contents and surface");

        let mut shapes = fixture.frame_shapes_with(vec![pointer::moved(pin.center())]);
        let mut faded = false;
        for frame in 0..10 {
            let (surface, text, rect) = paint(&shapes);
            if (surface / open_surface - text / open_text).abs() > 0.04 {
                mismatched.push((motion, from_child, frame, surface / open_surface, text / open_text));
            }
            if surface > 0.0 {
                assert_eq!(rect, open_rect, "the submenu keeps its frame while fading");
            }
            faded |= surface > 0.0 && surface < open_surface;
            fixture.advance(0.035);
            shapes = fixture.frame_shapes();
        }
        assert_eq!(faded, motion == MotionMode::Full, "the submenu respects the motion preference");
        assert_eq!(paint(&shapes), (0.0, 0.0, egui::Rect::NOTHING), "the submenu is gone after the transition");
    }
    assert!(mismatched.is_empty(), "submenu text and surface fade together (motion, from child, frame, surface, text): {mismatched:?}");
}

/// A menu bar in a memoized view underlines its mnemonics while Alt is held: the modifiers it paints by are a tracked
/// input, so the frame Alt goes down runs the view, and so does the frame it comes up, though its props stay the same.
/// In between the view replays again.
#[trial]
fn holding_alt_runs_the_memoized_view_of_a_menu_bar() {
    use craft_ui::contract::MemoView;
    use craft_ui::testing::{MemoRun, last_frame_memo_runs};
    let mut fixture = Fixture::new(|ui| {
        MemoView::new("title", MainMenu {}, main_menu).show(ui);
    });
    fixture.os(Os::Linux);
    fixture.settle();
    let frame = |fixture: &mut Fixture| {
        fixture.frame(Vec::new());
        last_frame_memo_runs(fixture.ctx()).iter().filter(|(_, _, run)| *run == MemoRun::Ran).count()
    };
    assert_eq!(frame(&mut fixture), 0, "the view replays");
    fixture.hold(Modifiers::ALT);
    assert!(frame(&mut fixture) > 0, "Alt going down runs the view, which underlines the mnemonics");
    assert_eq!(frame(&mut fixture), 0, "with Alt held the view replays again");
    fixture.hold(Modifiers::NONE);
    assert!(frame(&mut fixture) > 0, "Alt coming up runs the view, which drops the underlines");
}

/// What a window's own Space does: the canvas's momentary Hand, say.
#[derive(Clone, Copy, Debug, PartialEq, Eq, craft_ui::contract::CommandSet)]
#[command(prefix = "trialHand", scope = "trial.hand")]
#[non_exhaustive]
pub enum HandCommand {
    #[command(label = "Hand", default = "Space")]
    Hand,
}

/// Space on the menu bar that F10 or a lone Alt focused opens no menu: the press goes on to the window's own Space
/// command (a canvas's Hand), as in the reference application, where Space is always the Hand, and the shortcut gives
/// the keyboard back to the stop the bar took it from. Enter and Down still open the focused title's menu.
#[trial]
fn space_on_the_focused_bar_opens_no_menu_and_reaches_the_window() {
    use craft_ui::buttons::Button;
    use craft_ui::contract::ShowContainer as _;
    use craft_ui::layout_components::Stack;
    use craft_ui::runtime::commands::Commands as _;
    use craft_ui::runtime::focus::{FocusTarget, request};
    use std::cell::Cell;
    use std::rc::Rc;
    let (hands, clicks, button) = (Rc::new(Cell::new(0)), Rc::new(Cell::new(0)), Rc::new(Cell::new(None)));
    let (seen_hands, seen_clicks, seen_button) = (Rc::clone(&hands), Rc::clone(&clicks), Rc::clone(&button));
    let mut fixture = Fixture::new(move |ui| {
        let titles = vec![MenuTitle::new("&File", |ui| {
            MenuItem::new("&New").show(ui);
        })];
        MenuBar::new("Main menu", titles).show(ui);
        Stack::new().command_scope(<HandCommand as craft_ui::contract::CommandSet>::SCOPE).show(ui, |ui, cx| {
            while cx.take_command::<HandCommand>().is_some() {
                seen_hands.set(seen_hands.get() + 1);
            }
            let shown = Button::new("Layer").show(ui);
            if shown.clicked() {
                seen_clicks.set(seen_clicks.get() + 1);
            }
            seen_button.set(Some(shown.response.id));
        });
    });
    fixture.os(Os::Linux);
    fixture.settle();
    let layer = button.get().expect("the button ran");
    for (enter, alt) in [(None, false), (None, true), (Some(Key::Enter), false), (Some(Key::ArrowDown), false)] {
        request(fixture.ctx(), FocusTarget::Id(layer));
        fixture.settle();
        let before = (hands.get(), clicks.get());
        if alt {
            fixture.hold(Modifiers::ALT).settle();
            fixture.hold(Modifiers::NONE).settle();
        } else {
            fixture.key(Key::F10, Modifiers::NONE);
            fixture.settle();
        }
        assert!(fixture.focused_stop().is_some_and(|(id, _)| id != layer), "the bar takes the keyboard (alt {alt})");
        if let Some(key) = enter {
            fixture.key(key, Modifiers::NONE);
            fixture.settle();
            assert!(fixture.by_label("New").is_some(), "{key:?} opens the focused title's menu");
            assert_eq!((hands.get(), clicks.get()), before, "{key:?} reaches neither the window nor the button");
            fixture.key(Key::Escape, Modifiers::NONE);
            fixture.key(Key::Escape, Modifiers::NONE);
            fixture.settle();
            continue;
        }
        fixture.key(Key::Space, Modifiers::NONE);
        fixture.settle();
        assert!(fixture.by_label("New").is_none(), "Space opens no menu (alt {alt})");
        assert_eq!(fixture.focused_stop().map(|(id, _)| id), Some(layer), "Space takes the keyboard off the bar, back to the button (alt {alt})");
        assert_eq!(hands.get(), before.0 + 1, "the press reaches the window's Space command (alt {alt})");
        assert_eq!(clicks.get(), before.1, "and activates nothing else (alt {alt})");
    }
}

/// With nothing focused the window's document canvas is the key target: a bar that F10 or a lone Alt focused then
/// gives the keyboard back to the canvas, so Space, the canvas's Hand, matches there and leaves the bar in one press.
#[trial]
fn space_on_a_bar_focused_from_nothing_goes_to_the_document_canvas() {
    use craft_ui::contract::ShowContainer as _;
    use craft_ui::layout_components::Stack;
    use craft_ui::runtime::commands::Commands as _;
    use craft_ui::runtime::focus::{KeyUse, host_canvas};
    use std::cell::Cell;
    use std::rc::Rc;
    let canvas = egui::Id::unique("document canvas");
    let hands = Rc::new(Cell::new(0));
    let seen_hands = Rc::clone(&hands);
    let mut fixture = Fixture::new(move |ui| {
        let titles = vec![MenuTitle::new("&File", |ui| {
            MenuItem::new("&New").show(ui);
        })];
        MenuBar::new("Main menu", titles).show(ui);
        Stack::new().command_scope(<HandCommand as craft_ui::contract::CommandSet>::SCOPE).show(ui, |ui, cx| {
            while cx.take_command::<HandCommand>().is_some() {
                seen_hands.set(seen_hands.get() + 1);
            }
            let rect = ui.available_rect_before_wrap();
            ui.interact(rect, canvas, egui::Sense::click());
            host_canvas(ui.ctx(), canvas, KeyUse::CANVAS);
        });
    });
    fixture.os(Os::Linux);
    fixture.settle();
    for alt in [false, true] {
        assert!(fixture.focused_stop().is_none_or(|(id, _)| id == canvas), "nothing but the canvas holds the keyboard (alt {alt})");
        if alt {
            fixture.hold(Modifiers::ALT).settle();
            fixture.hold(Modifiers::NONE).settle();
        } else {
            fixture.key(Key::F10, Modifiers::NONE);
            fixture.settle();
        }
        assert!(fixture.focused_stop().is_some_and(|(id, _)| id != canvas), "the bar takes the keyboard (alt {alt})");
        let before = hands.get();
        fixture.key(Key::Space, Modifiers::NONE);
        fixture.settle();
        assert!(fixture.by_label("New").is_none(), "Space opens no menu (alt {alt})");
        assert_eq!(hands.get(), before + 1, "Space reaches the canvas's command (alt {alt})");
        assert_eq!(fixture.focused_stop().map(|(id, _)| id), Some(canvas), "and the keyboard goes to the canvas (alt {alt})");
    }
}

/// Tc-9 (3): the selection of a focused field holds while a menu the window's menu bar opened has the keyboard, which
/// goes back to the field: the bar's Edit menu shows Copy enabled for it. The field kept its selection only for its own
/// edit menu, so Copy was disabled there.
#[trial]
fn a_fields_selection_holds_while_the_menu_bar_has_the_keyboard() {
    use craft_ui::contract::{Bind, Props as _};
    use craft_ui::text::TextField;
    use std::cell::RefCell;
    let text = RefCell::new("hello".to_owned());
    let mut fixture = Fixture::new(move |ui| {
        let titles = vec![MenuTitle::new("&Edit", |ui| {
            MenuItem::command(EditCommands::Copy).show(ui);
        })];
        MenuBar::new("Main menu", titles).show(ui);
        TextField::new("Name", Bind::bound(&mut *text.borrow_mut())).id_salt("name").show(ui);
    });
    fixture.os(Os::Linux);
    fixture.settle();
    let field = fixture.by_label("Name").expect("the field");
    fixture.click(&field).settle();
    fixture.key(Key::A, Modifiers::CTRL).settle();
    let edit = fixture.by_label("Edit").expect("the Edit title");
    fixture.click(&edit).settle();
    let copy = fixture.by_label("Copy").expect("the Edit menu is open");
    assert!(!fixture.tree().is_disabled_key(copy.node), "Copy applies to the field's selection");
}

/// Whether the latest frame paints a focus ring (a stroke at least two points wide) close around `target`, not around
/// the whole bar.
fn ringed(fixture: &mut Fixture, target: egui::Rect) -> bool {
    let around = |ring: egui::Rect| ring.expand(1.0).contains_rect(target) && target.expand(4.0).contains_rect(ring);
    fixture.frame_shapes().iter().any(|shape| match shape {
        egui::Shape::Rect(rect) if rect.stroke.width >= 2.0 => around(rect.rect),
        egui::Shape::Path(path) if path.stroke.width >= 2.0 => around(egui::Rect::from_points(&path.points)),
        _ => false,
    })
}

/// The title that Tab, F10 or an arrow key moves the keyboard to is ringed, as a focused button is, and the title the
/// keyboard left is not.
#[trial]
fn the_focused_title_shows_the_focus_ring() {
    let mut rig = rig(Direction::Ltr);
    let fixture = &mut rig.fixture;
    fixture.key(Key::Tab, Modifiers::NONE).settle();
    let (bar, file) = fixture.focused_stop().and_then(|(bar, part)| Some((bar, part?))).expect("Tab focuses a title");
    let file_rect = fixture.part_rect(bar, file).expect("the focused title's rect");
    assert!(ringed(fixture, file_rect), "Tab rings the title it focuses");
    fixture.key(Key::ArrowRight, Modifiers::NONE).settle();
    let edit = fixture.focused_stop().and_then(|(_, part)| part).expect("Right focuses the next title");
    assert_ne!(edit, file, "Right moves to another title");
    let edit_rect = fixture.part_rect(bar, edit).expect("the next title's rect");
    assert!(ringed(fixture, edit_rect), "Right rings the title it moves to");
    assert!(!ringed(fixture, file_rect), "the title the keyboard left loses its ring");
    fixture.key(Key::Escape, Modifiers::NONE).settle();
    fixture.key(Key::F10, Modifiers::NONE).settle();
    let first = fixture.focused_stop().and_then(|(_, part)| part).expect("F10 focuses the first title");
    let first_rect = fixture.part_rect(bar, first).expect("the first title's rect");
    assert!(ringed(fixture, first_rect), "F10 rings the title it focuses");
}

/// Whether a frame painted any underlined text: a mnemonic underline is a text format's underline.
fn underlines_text(shapes: &[egui::Shape]) -> bool {
    shapes.iter().any(|shape| match shape {
        egui::Shape::Text(text) => !text.underline.is_empty() || text.galley.job.sections.iter().any(|section| !section.format.underline.is_empty()),
        _ => false,
    })
}

/// Regression: a view's own bar with its keyboard off takes no Alt+letter (those stay with the app menu), yet it
/// underlined its titles' mnemonics while Alt was held, promising a key that opens nothing. A bar that takes the keyboard
/// still underlines them. The title carries its access key in the accessibility tree on the same terms.
#[trial]
fn a_bar_without_the_keyboard_underlines_no_mnemonic_while_alt_is_held() {
    for keyboard in [true, false] {
        let mut fixture = Fixture::new(move |ui| {
            let titles = vec![MenuTitle::new("&Scene", |ui| {
                MenuItem::new("Sphere").show(ui);
            })];
            MenuBar::new("View menu", titles).in_view(true).keyboard(keyboard).show(ui);
        });
        fixture.os(Os::Linux);
        fixture.settle();
        let title = fixture.by_label("Scene").expect("the title is in the access tree");
        assert_eq!(
            fixture.tree().access_key_of(title.node).is_some(),
            keyboard,
            "keyboard {keyboard}: the title carries its access key only where Alt+letter opens it"
        );
        assert!(!underlines_text(&fixture.frame_shapes()), "keyboard {keyboard}: no underline without Alt");
        fixture.hold(Modifiers::ALT);
        let shapes = fixture.frame_shapes();
        assert_eq!(
            underlines_text(&shapes),
            keyboard,
            "keyboard {keyboard}: the mnemonic is underlined while Alt is held only where Alt+letter opens it"
        );
    }
}

/// A Windows window with a File, Edit and Help bar that Alt reaches only when `alt_keys`, and a Layer button for the
/// bar to give the keyboard back to; returns the fixture and the button's id.
fn alt_keys_rig(alt_keys: bool) -> (Fixture, egui::Id) {
    use std::cell::Cell;
    use std::rc::Rc;
    let button = Rc::new(Cell::new(None));
    let seen = Rc::clone(&button);
    let mut fixture = Fixture::new(move |ui| {
        seen.set(Some(craft_ui::buttons::Button::new("Layer").show(ui).response.id));
        let titles = vec![
            MenuTitle::new("&File", |ui| {
                MenuItem::new("&New").show(ui);
            }),
            MenuTitle::new("&Edit", |ui| {
                MenuItem::new("Cu&t").show(ui);
            }),
            MenuTitle::new("&Help", |ui| {
                MenuItem::new("&About").show(ui);
            }),
        ];
        MenuBar::new("Main menu", titles).alt_keys(alt_keys).show(ui);
    });
    fixture.os(Os::Windows);
    fixture.settle();
    let layer = button.get().expect("the button ran");
    (fixture, layer)
}

/// Puts the keyboard on the button `layer`.
fn focus_layer(fixture: &mut Fixture, layer: egui::Id) {
    use craft_ui::runtime::focus::{FocusTarget, request};
    request(fixture.ctx(), FocusTarget::Id(layer));
    fixture.settle();
    assert_eq!(fixture.focused_stop().map(|(id, _)| id), Some(layer), "the button takes the keyboard");
}

/// Takes the keyboard off the bar and closes its menu with the Escapes the bar takes, two at most, until the button
/// `layer` has the keyboard again. An Escape on the button itself would let the keyboard go (L-245).
fn leave_bar(fixture: &mut Fixture, layer: egui::Id) {
    for _ in 0..2 {
        if fixture.focused_stop().is_some_and(|(id, _)| id == layer) {
            break;
        }
        fixture.key(Key::Escape, Modifiers::NONE).settle();
    }
}

/// With `alt_keys` off a released lone Alt leaves the keyboard where it was and Alt with a title's letter opens no
/// menu, while F10, a letter on the bar F10 focused and a click on a title still work. Ctrl+Alt with a letter (AltGr on
/// Windows) opens no menu either way. With `alt_keys` on, the default, the same keys focus and open the bar.
#[trial]
fn a_bar_without_alt_keys_leaves_alt_to_the_app_and_keeps_f10_its_letters_and_clicks() {
    for alt_keys in [true, false] {
        let (mut fixture, layer) = alt_keys_rig(alt_keys);
        focus_layer(&mut fixture, layer);
        fixture.hold(Modifiers::ALT).settle();
        fixture.hold(Modifiers::NONE).settle();
        let on_bar = |fixture: &Fixture| fixture.focused_stop().is_some_and(|(id, _)| id != layer);
        assert_eq!(on_bar(&fixture), alt_keys, "alt_keys {alt_keys}: a lone Alt focuses the bar only where Alt reaches it");
        leave_bar(&mut fixture, layer);
        assert_eq!(fixture.focused_stop().map(|(id, _)| id), Some(layer), "alt_keys {alt_keys}: the button has the keyboard again");

        fixture.key(Key::F, Modifiers::ALT);
        fixture.settle();
        assert_eq!(fixture.by_label("New").is_some(), alt_keys, "alt_keys {alt_keys}: Alt+F opens File only where Alt reaches the bar");
        leave_bar(&mut fixture, layer);
        fixture.key(Key::E, Modifiers::CTRL | Modifiers::ALT);
        fixture.settle();
        assert!(fixture.by_label("Cut").is_none(), "alt_keys {alt_keys}: Ctrl+Alt+E opens no menu");

        fixture.key(Key::F10, Modifiers::NONE);
        fixture.settle();
        assert!(on_bar(&fixture), "alt_keys {alt_keys}: F10 focuses the bar");
        fixture.key(Key::E, Modifiers::NONE);
        fixture.settle();
        assert!(fixture.by_label("Cut").is_some(), "alt_keys {alt_keys}: E on the focused bar opens Edit");
        leave_bar(&mut fixture, layer);

        let help = fixture.by_label("Help").expect("the Help title");
        fixture.click(&help).settle();
        assert!(fixture.by_label("About").is_some(), "alt_keys {alt_keys}: a click on Help opens it");
    }
}

/// With `alt_keys` off an Alt+letter the keymap binds to an enabled command still runs that command, once, and opens
/// no menu.
#[trial]
fn a_bar_without_alt_keys_leaves_a_bound_alt_letter_to_its_command() {
    use craft_ui::runtime::commands::{AppCatalog, Binding, CommandDef, CommandInput, Scope};
    use craft_ui::runtime::frame::take_output;
    const RULERS: &str = "barTrial.rulers";
    let (mut fixture, _) = alt_keys_rig(false);
    let binding = Binding::parse("Alt+F").expect("the trial's chord parses");
    let catalog = AppCatalog::new(vec![CommandDef::new(RULERS, "Rulers", Scope::app()).with_default(binding)], 1).expect("the trial's catalog");
    fixture.commands(CommandInput::new().catalog(catalog)).settle();
    take_output(fixture.ctx());
    fixture.key(Key::F, Modifiers::ALT);
    fixture.settle();
    let fired: Vec<String> = take_output(fixture.ctx()).fired.into_iter().map(|fired| fired.command.id).collect();
    assert_eq!(fired, [RULERS], "the bound Alt+F runs its command once");
    assert!(fixture.by_label("New").is_none(), "and opens no menu");
}

/// A bar Alt does not reach carries no access keys and underlines no mnemonic while Alt is held, since Alt+letter
/// opens nothing there; once F10 focuses it, its letters open titles, and it carries and underlines them. A bar Alt
/// reaches carries them throughout and underlines them while Alt is held.
#[trial]
fn a_bar_without_alt_keys_shows_its_access_keys_only_while_it_has_focus() {
    for alt_keys in [true, false] {
        let (mut fixture, layer) = alt_keys_rig(alt_keys);
        focus_layer(&mut fixture, layer);
        let file = fixture.by_label("File").expect("the File title");
        assert_eq!(
            fixture.tree().access_key_of(file.node).is_some(),
            alt_keys,
            "alt_keys {alt_keys}: the unfocused title carries its access key only where Alt+letter opens it"
        );
        fixture.hold(Modifiers::ALT);
        assert_eq!(
            underlines_text(&fixture.frame_shapes()),
            alt_keys,
            "alt_keys {alt_keys}: holding Alt underlines the mnemonics only where Alt+letter opens them"
        );
        fixture.hold(Modifiers::NONE).settle();
        if !alt_keys {
            fixture.key(Key::F10, Modifiers::NONE);
            fixture.settle();
        }
        assert!(fixture.focused_stop().is_some_and(|(id, _)| id != layer), "alt_keys {alt_keys}: the bar has the keyboard");
        let file = fixture.by_label("File").expect("the File title");
        assert!(fixture.tree().access_key_of(file.node).is_some(), "alt_keys {alt_keys}: the focused bar's title carries its access key");
        assert!(underlines_text(&fixture.frame_shapes()), "alt_keys {alt_keys}: the focused bar underlines its mnemonics");
    }
}

/// A lone Alt in a field that holds drafts alerts instead of taking the keyboard to the bar. Where Alt does not reach
/// the bar, the tap would move nothing, so it does not alert; either way the field keeps the keyboard.
#[trial]
fn a_lone_alt_in_a_draft_field_alerts_only_where_alt_reaches_the_bar() {
    use craft_behavior::CanvasView;
    use craft_behavior::kurbo::{Point, Size};
    use craft_ui::runtime::frame::take_output;
    use craft_ui::text::ZoomField;
    let canvas = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0));
    let view = CanvasView::new(canvas, Point::new(1000.0, 750.0), 1.0);
    for alt_keys in [true, false] {
        let mut fixture = Fixture::new(move |ui| {
            let titles = vec![MenuTitle::new("&File", |ui| {
                MenuItem::new("&New").show(ui);
            })];
            MenuBar::new("Main menu", titles).alt_keys(alt_keys).show(ui);
            let _ = ZoomField::new("Zoom", Some(view), Size::new(2000.0, 1500.0)).show(ui);
        });
        fixture.os(Os::Windows);
        fixture.settle();
        let zoom = fixture.by_label("Zoom").expect("the zoom field");
        fixture.click(&zoom).settle();
        let field = fixture.focused_stop().expect("the click focuses the field");
        take_output(fixture.ctx());
        fixture.hold(Modifiers::ALT).settle();
        fixture.hold(Modifiers::NONE).settle();
        assert_eq!(take_output(fixture.ctx()).refused, alt_keys, "alt_keys {alt_keys}: the lone Alt alerts only where Alt reaches the bar");
        assert_eq!(fixture.focused_stop(), Some(field), "alt_keys {alt_keys}: the field keeps the keyboard");
    }
}

/// Alt+Tab away and back with `alt_keys` either way: that Alt release is no lone Alt, so the bar does not take the
/// keyboard, and the next lone Alt focuses the bar only where Alt reaches it.
#[trial]
fn after_alt_tab_a_lone_alt_focuses_the_bar_only_where_alt_reaches_it() {
    use egui::Event;
    for alt_keys in [true, false] {
        let (mut fixture, layer) = alt_keys_rig(alt_keys);
        focus_layer(&mut fixture, layer);
        fixture.hold(Modifiers::ALT).settle();
        fixture.frame(vec![Event::WindowFocused(false)]);
        fixture.hold(Modifiers::NONE);
        fixture.frame(Vec::new());
        fixture.frame(vec![Event::WindowFocused(true)]).settle();
        assert_eq!(fixture.focused_stop().map(|(id, _)| id), Some(layer), "alt_keys {alt_keys}: the Alt of Alt+Tab leaves the button the keyboard");
        fixture.hold(Modifiers::ALT).settle();
        fixture.hold(Modifiers::NONE).settle();
        let on_bar = fixture.focused_stop().is_some_and(|(id, _)| id != layer);
        assert_eq!(on_bar, alt_keys, "alt_keys {alt_keys}: the next lone Alt focuses the bar only where Alt reaches it");
    }
}

/// A window with a File title and what `field` shows under it, with the keyboard in the control labelled "Name".
fn typing_under_a_bar(mut field: impl FnMut(&mut egui::Ui) + 'static) -> (Fixture, Rc<Cell<Id>>) {
    let bar = Rc::new(Cell::new(Id::NULL));
    let seen = Rc::clone(&bar);
    let mut fixture = Fixture::new(move |ui| {
        let titles = vec![MenuTitle::new("&File", |ui| {
            MenuItem::new("Open file").show(ui);
        })];
        seen.set(MenuBar::new("Main menu", titles).show(ui).response.id);
        field(ui);
    });
    fixture.os(Os::Windows).settle();
    let name = fixture.by_label("Name").expect("the field");
    fixture.click(&name).settle();
    fixture.advance(1.0).settle();
    (fixture, bar)
}

/// While a text field has the keyboard, F10 and a lone Alt move it to the bar and Escape gives it back to the field with
/// what was typed; Alt with a title's letter opens that title. None of them types into the field.
#[trial]
fn the_menu_keys_reach_the_bar_from_a_text_field() {
    use craft_ui::contract::Bind;
    use craft_ui::text::TextField;
    use std::cell::RefCell;
    let text = Rc::new(RefCell::new(String::new()));
    let held = Rc::clone(&text);
    let (mut fixture, bar) = typing_under_a_bar(move |ui| {
        TextField::new("Name", Bind::bound(&mut *held.borrow_mut())).show(ui);
    });
    fixture.type_text("ab").settle();
    let field = fixture.focused_stop();
    assert!(fixture.ctx().text_edit_focused(), "the field has the keyboard");
    for key in ["Alt", "F10"] {
        match key {
            "Alt" => fixture.hold(Modifiers::ALT).settle().hold(Modifiers::NONE).settle(),
            _ => fixture.key(Key::F10, Modifiers::NONE).settle(),
        };
        assert_eq!(fixture.focused_stop(), Some((bar.get(), Some(PartKey::new("title").at(0)))), "{key} moves the keyboard to the first title");
        fixture.key(Key::Escape, Modifiers::NONE).settle();
        assert_eq!(fixture.focused_stop(), field, "{key}: Escape gives the keyboard back to the field");
    }
    fixture.type_text("c").settle();
    assert_eq!(*text.borrow(), "abc", "the typing goes on where it was");
    // Linux sends the letter's text beside the press.
    let letter = Event::Key { key: Key::F, physical_key: Some(Key::F), pressed: true, repeat: false, modifiers: Modifiers::ALT };
    fixture.hold(Modifiers::ALT).frame(vec![letter, Event::Text("f".to_owned())]).settle();
    fixture.hold(Modifiers::NONE).settle();
    assert!(fixture.by_label("Open file").is_some(), "Alt+F opens File");
    assert_eq!(*text.borrow(), "abc", "and types nothing");
}

/// What a text field types with Alt stays typing: an AltGr character, the text an input method commits for a press and an
/// Alt+numpad code go into the field. None moves the keyboard to the bar or opens a menu.
#[trial]
fn altgr_and_an_alt_code_type_into_the_field_and_leave_the_bar_alone() {
    use craft_ui::contract::Bind;
    use craft_ui::text::TextField;
    use std::cell::RefCell;
    let text = Rc::new(RefCell::new(String::new()));
    let held = Rc::clone(&text);
    let (mut fixture, _) = typing_under_a_bar(move |ui| {
        TextField::new("Name", Bind::bound(&mut *held.borrow_mut())).show(ui);
    });
    let field = fixture.focused_stop();
    let press = |key, physical, pressed, modifiers| Event::Key { key, physical_key: Some(physical), pressed, repeat: false, modifiers };
    // AltGr on Windows is Ctrl+Alt.
    let altgr = Modifiers { alt: true, ctrl: true, command: true, ..Modifiers::NONE };
    fixture.hold(altgr).frame(vec![press(Key::AltRight, Key::AltRight, true, altgr)]);
    fixture.frame(vec![press(Key::F, Key::F, true, altgr), Event::Text("đ".to_owned())]).frame(vec![press(Key::F, Key::F, false, altgr)]);
    fixture.hold(Modifiers::NONE).frame(vec![press(Key::AltRight, Key::AltRight, false, Modifiers::NONE)]).settle();
    assert_eq!(*text.borrow(), "đ", "AltGr+F types its character");
    assert_eq!(fixture.focused_stop(), field, "and the keyboard stays in the field");
    let committed = Event::Ime(egui::ImeEvent::Commit("ğ".to_owned()));
    fixture.hold(Modifiers::ALT).frame(vec![press(Key::F, Key::F, true, Modifiers::ALT), committed]);
    fixture.frame(vec![press(Key::F, Key::F, false, Modifiers::ALT)]).hold(Modifiers::NONE).settle();
    assert_eq!(*text.borrow(), "đğ", "the text an input method commits for Alt+F is typed");
    assert!(fixture.by_label("Open file").is_none(), "and opens no menu");
    assert_eq!(fixture.focused_stop(), field, "and the keyboard stays in the field");
    fixture.hold(Modifiers::ALT).settle();
    for (key, physical) in [(Key::Num6, Key::Numpad6), (Key::Num5, Key::Numpad5)] {
        fixture.frame(vec![press(key, physical, true, Modifiers::ALT)]).frame(vec![press(key, physical, false, Modifiers::ALT)]);
    }
    fixture.hold(Modifiers::NONE).settle();
    assert_eq!(*text.borrow(), "đğA", "Alt+65 types its character");
    assert_eq!(fixture.focused_stop(), field, "and the keyboard stays in the field");
    assert!(fixture.by_label("Open file").is_none(), "no menu opens");
}

/// Text typed in the frame of the key or the Alt tap that moves the keyboard to the bar still goes into the field, as in a slow frame.
#[trial]
fn text_typed_in_the_frame_of_a_menu_key_stays_in_the_field() {
    use craft_ui::contract::Bind;
    use craft_ui::text::TextField;
    use std::cell::RefCell;
    let press = |key, pressed, modifiers| Event::Key { key, physical_key: Some(key), pressed, repeat: false, modifiers };
    let (none, alt) = (Modifiers::NONE, Modifiers::ALT);
    let keys: [(&str, Vec<Event>, bool); 3] = [
        ("F10", vec![press(Key::F10, true, none), press(Key::F10, false, none)], false),
        ("Alt", vec![Event::ModifiersChanged(alt), Event::ModifiersChanged(none)], false),
        ("Alt+F", vec![press(Key::AltLeft, true, alt), press(Key::F, true, alt), press(Key::F, false, alt), press(Key::AltLeft, false, none)], true),
    ];
    for (name, events, opens) in keys {
        let text = Rc::new(RefCell::new(String::new()));
        let held = Rc::clone(&text);
        let (mut fixture, bar) = typing_under_a_bar(move |ui| {
            TextField::new("Name", Bind::bound(&mut *held.borrow_mut())).show(ui);
        });
        let typed = vec![press(Key::X, true, none), Event::Text("x".to_owned()), press(Key::X, false, none)];
        fixture.frame(typed.into_iter().chain(events).collect()).settle();
        assert_eq!(*text.borrow(), "x", "{name}: the text is typed");
        assert_eq!(fixture.by_label("Open file").is_some(), opens, "{name}: opens the menu");
        if !opens {
            assert_eq!(fixture.focused_stop().map(|stop| stop.0), Some(bar.get()), "{name}: the keyboard is on the bar");
        }
    }
}
