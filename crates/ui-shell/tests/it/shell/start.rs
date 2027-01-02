//! `StartScreen`: which part of the page takes a double click, what a recent file's menu offers, where host sections
//! sit, and how a pinned folder lists its files.

use craft_theme::{AppSizes, SizeValue};
use craft_ui::buttons::Button;
use craft_ui::contract::{Bind, Role, Show as _};
use craft_ui::display::Text;
use craft_ui::runtime::commands::{AppCatalog, Binding, CommandInput};
use craft_ui::runtime::env::{Env, RootEnv};
use craft_ui::runtime::open::OpenRequest;
use craft_ui::shell::{
    FolderListing, PINNED_FILES_SHOWN, PinnedFile, PinnedFolder, RecentFile, RecentList, RecentRemove, RecentRows, RecentSort, RecentView,
    ShellWords, StartAction, StartLayout, StartLink, StartPlace, StartScreen, Template,
};
use craft_ui::testing::pointer::{moved, secondary};
use craft_ui::testing::{Fixture, Target, trial};
use egui::{Key, Modifiers};
use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

type Log = Rc<RefCell<Vec<StartAction>>>;

#[trial]
fn recent_files_follow_the_supplied_list_when_cleared() {
    let files = Rc::new(RefCell::new(vec![
        RecentFile::new("/tmp/first", "First document"),
        RecentFile::new("/tmp/second", "Second document"),
        RecentFile::new("/tmp/third", "Third document"),
    ]));
    let supplied = files.clone();
    let mut fixture = Fixture::new(move |ui| {
        let (mut view, mut sort) = (RecentView::List, RecentSort::Opened);
        let current = supplied.borrow().clone();
        let out = StartScreen::new(Bind::bound(&mut view), Bind::bound(&mut sort), &current)
            .drop_hint("Drop files here")
            .section(StartPlace::BeforeRecent, |ui, _| {
                Text::new("Welcome").show(ui);
            })
            .show(ui);
        for action in out.actions {
            match action {
                StartAction::RemoveRecent(path) => supplied.borrow_mut().retain(|file| file.path != path),
                StartAction::ClearRecent => supplied.borrow_mut().clear(),
                _ => {}
            }
        }
    });
    fixture.room(egui::Vec2::new(1100.0, 700.0)).settle();
    let row = fixture.by_label("Second document, /tmp").expect("the recent row");
    fixture.frame(vec![moved(row.center())]).idle(2);
    let remove = fixture.by_label("Remove Second document from Recent").expect("the remove button");
    fixture.click(&remove).idle(2);
    assert_eq!(files.borrow().len(), 2);
    let row = fixture.by_label("First document, /tmp").expect("the recent row");
    let at = row.center();
    fixture.frame(vec![moved(at)]).frame(vec![secondary(at, true)]).frame(vec![secondary(at, false)]).idle(2);
    let clear = fixture.by_label("Clear Recent Files").expect("the recent menu");
    fixture.click(&clear).idle(3);
    assert!(files.borrow().is_empty());
    assert!(fixture.by_label("First document, /tmp").is_none(), "removed files no longer appear");
    assert!(fixture.by_label("Drop files here").is_some(), "the empty hint appears");
}

/// A start screen of two recent files and a link in a room wide enough for the rail; every action it reports goes to
/// the log.
fn screen() -> (Fixture, Log) {
    let log: Log = Rc::default();
    let seen = Rc::clone(&log);
    let files = vec![RecentFile::new("/tmp/work/Poster.psd", "Poster.psd"), RecentFile::new("/tmp/work/Flyer.psd", "Flyer.psd")];
    let links = vec![StartLink::url("Docs", None, "https://example.test/docs")];
    let (mut view, mut sort) = (RecentView::Grid, RecentSort::Opened);
    let mut fixture = Fixture::new(move |ui| {
        let out = StartScreen::new(Bind::bound(&mut view), Bind::bound(&mut sort), &files).links(&links).show(ui);
        seen.borrow_mut().extend(out.actions);
    });
    fixture.room(egui::Vec2::new(1100.0, 700.0));
    fixture.settle();
    log.borrow_mut().clear();
    (fixture, log)
}

/// Two clicks at one point, inside the double-click time.
fn double_click(fixture: &mut Fixture, target: &Target) {
    let at = target.center();
    fixture.click_at(at).click_at(at);
}

fn opens(log: &Log) -> usize {
    log.borrow().iter().filter(|action| **action == StartAction::Open).count()
}

/// The page's own room takes a double click as Open; a card, a button and a rail link keep theirs, because they sit
/// above the page's room.
#[trial]
fn a_double_click_on_the_empty_room_opens_and_one_on_a_card_opens_only_its_file() {
    let (mut fixture, log) = screen();

    let corner = fixture.shown().max - egui::vec2(30.0, 30.0);
    fixture.click_at(corner).click_at(corner);
    assert_eq!(*log.borrow(), vec![StartAction::Open], "a double click on empty room opens a file once");

    log.borrow_mut().clear();
    let card = fixture.by_label("Poster.psd").expect("the card shows");
    double_click(&mut fixture, &card);
    let poster = PathBuf::from("/tmp/work/Poster.psd");
    assert!(!log.borrow().is_empty(), "a click on a card opens its file");
    assert!(log.borrow().iter().all(|action| *action == StartAction::OpenRecent(poster.clone())), "only the card's file opens: {:?}", log.borrow());

    log.borrow_mut().clear();
    let new = fixture.by_label("New…").expect("New shows");
    double_click(&mut fixture, &new);
    assert_eq!(opens(&log), 0, "a double click on New does not open a file: {:?}", log.borrow());

    log.borrow_mut().clear();
    let open = fixture.by_label("Open…").expect("Open shows");
    fixture.click(&open);
    let single = opens(&log);
    log.borrow_mut().clear();
    // The double click starts a new click count.
    fixture.advance(1.0);
    double_click(&mut fixture, &open);
    assert_eq!(opens(&log), 2 * single, "Open reports its own two clicks and the page's room adds none");

    log.borrow_mut().clear();
    let link = fixture.by_label("Docs").expect("the rail link shows");
    double_click(&mut fixture, &link);
    assert_eq!(opens(&log), 0, "a double click on a rail link opens no file: {:?}", log.borrow());
}

/// The start screen in the document area of a canvas panel, which senses its own surface too, still takes the double
/// click on its empty room as Open.
#[trial]
fn a_start_screen_in_a_canvas_panel_takes_the_double_click_on_its_empty_room() {
    use craft_ui::shell::CanvasPanel;
    let log: Log = Rc::default();
    let seen = Rc::clone(&log);
    let (mut view, mut sort) = (RecentView::Grid, RecentSort::Opened);
    let mut fixture = Fixture::new(move |ui| {
        let _ = CanvasPanel::new().show(ui, |ui, _| {
            let out = StartScreen::new(Bind::bound(&mut view), Bind::bound(&mut sort), &[]).show(ui);
            seen.borrow_mut().extend(out.actions);
        });
    });
    fixture.room(egui::Vec2::new(1100.0, 700.0)).settle();
    let corner = fixture.shown().max - egui::vec2(30.0, 30.0);
    fixture.click_at(corner);
    assert_eq!(opens(&log), 0, "one click opens no file");
    fixture.click_at(corner);
    assert_eq!(opens(&log), 1, "a double click opens a file once");
}

/// The row of the recent file named `file`: a list row whose name starts with the file's name and carries its folder.
fn recent_row(fixture: &Fixture, file: &str) -> Option<Target> {
    [Role::LIST_ITEM, Role::LIST_BOX_OPTION]
        .into_iter()
        .flat_map(|role| fixture.by_role(role))
        .find(|row| fixture.tree().name_of(row.node).is_some_and(|name| name.starts_with(file)))
}

/// A recent row opens its file on a click, shows its remove part on hover and reports that file's removal, and the
/// row's menu clears the list.
#[trial]
fn a_recent_row_names_its_full_path_and_reveals_remove_on_hover_or_focus() {
    let log: Log = Rc::default();
    let seen = Rc::clone(&log);
    let files = vec![RecentFile::new("/tmp/work/Poster.psd", "Poster.psd"), RecentFile::new("/tmp/work/Flyer.psd", "Flyer.psd")];
    let mut fixture = Fixture::new(move |ui| {
        let out = RecentList::new(&files).show(ui);
        seen.borrow_mut().extend(out.actions);
    });
    fixture.room(egui::Vec2::new(700.0, 500.0));
    fixture.settle();
    log.borrow_mut().clear();

    let poster = PathBuf::from("/tmp/work/Poster.psd");
    let row = recent_row(&fixture, "Poster.psd").expect("the row shows");
    let name = fixture.tree().name_of(row.node).map(str::to_owned);
    assert!(name.is_some_and(|text| text.contains("/tmp/work")), "the row's name carries the file's folder");
    fixture.click(&row).idle(2);
    assert!(log.borrow().contains(&StartAction::OpenRecent(poster.clone())), "a click opens the row's file: {:?}", log.borrow());

    // Focus stays on the Flyer row after its click; Enter opens it again, and the pointer far away leaves the remove
    // part revealed by focus alone.
    log.borrow_mut().clear();
    let flyer = recent_row(&fixture, "Flyer.psd").expect("the second row shows");
    fixture.click(&flyer).idle(2);
    log.borrow_mut().clear();
    fixture.frame(vec![moved(egui::pos2(1.0, 1.0))]);
    fixture.idle(2);
    let buttons_focused = fixture.by_role(Role::BUTTON).len();
    fixture.key(Key::Enter, Modifiers::NONE).idle(2);
    assert!(
        log.borrow().contains(&StartAction::OpenRecent(PathBuf::from("/tmp/work/Flyer.psd"))),
        "Enter on the focused row opens its file: {:?}",
        log.borrow()
    );

    log.borrow_mut().clear();
    let at = row.center();
    fixture.frame(vec![moved(at)]);
    fixture.idle(2);
    let revealed = fixture.by_role(Role::BUTTON);
    assert!(revealed.len() > buttons_focused - 1, "hovering a row keeps its remove part shown");
    let remove = revealed
        .into_iter()
        .find(|button| row.rect.contains(button.center()) && button.center().x > row.center().x)
        .expect("hovering the row reveals its remove part");
    fixture.click(&remove).idle(2);
    assert!(log.borrow().contains(&StartAction::RemoveRecent(poster)), "the remove part removes that row's file: {:?}", log.borrow());

    log.borrow_mut().clear();
    let at = recent_row(&fixture, "Flyer.psd").expect("the second row shows").center();
    fixture.frame(vec![moved(at)]);
    fixture.frame(vec![secondary(at, true)]);
    fixture.frame(vec![secondary(at, false)]);
    fixture.idle(3);
    // The menu lists Open, Remove, Clear and Show in Folder, in that order.
    let clear = fixture.by_role(Role::MENU_ITEM).into_iter().nth(2).expect("the row's menu offers Clear");
    fixture.click(&clear).idle(2);
    assert!(log.borrow().contains(&StartAction::ClearRecent), "Clear reports ClearRecent: {:?}", log.borrow());
}

/// `RecentRemove::Always` draws every row's remove part with the pointer away and nothing focused, where the default
/// draws none, and the shown part removes its own row's file. Both lists expose every row's part: a hidden one keeps
/// its node (L-200).
#[trial]
fn a_list_that_always_shows_remove_offers_it_on_every_row_at_rest() {
    let drawn = |fixture: &mut Fixture, removes: &[Target]| {
        let shapes = fixture.frame_shapes();
        removes.iter().filter(|remove| shapes.iter().any(|shape| remove.rect.contains_rect(shape.visual_bounding_rect()))).count()
    };
    let at_rest = |remove: RecentRemove| {
        let log: Log = Rc::default();
        let seen = Rc::clone(&log);
        let files = vec![RecentFile::new("/tmp/work/Poster.psd", "Poster.psd"), RecentFile::new("/tmp/work/Flyer.psd", "Flyer.psd")];
        let mut fixture = Fixture::new(move |ui| {
            let out = RecentList::new(&files).remove(remove).show(ui);
            seen.borrow_mut().extend(out.actions);
        });
        fixture.room(egui::Vec2::new(700.0, 500.0));
        fixture.settle();
        fixture.frame(vec![moved(egui::pos2(699.0, 499.0))]);
        fixture.idle(2);
        let removes: Vec<Target> = fixture
            .by_role(Role::BUTTON)
            .into_iter()
            .filter(|button| fixture.tree().name_of(button.node).is_some_and(|name| name.starts_with("Remove")))
            .collect();
        (fixture, log, removes)
    };
    let (mut fixture, _, hidden) = at_rest(RecentRemove::Revealed);
    assert_eq!(hidden.len(), 2, "the default list exposes one remove part per row");
    assert_eq!(drawn(&mut fixture, &hidden), 0, "the default list keeps its remove parts hidden at rest");
    let (mut fixture, log, shown) = at_rest(RecentRemove::Always);
    assert_eq!(drawn(&mut fixture, &shown), 2, "the always list shows one remove part per row");
    let flyer = recent_row(&fixture, "Flyer.psd").expect("the Flyer row shows");
    let remove = shown.iter().find(|button| flyer.rect.contains(button.center())).expect("the Flyer row has its remove part");
    fixture.click(remove).idle(2);
    assert_eq!(
        log.borrow().as_slice(),
        [StartAction::RemoveRecent(PathBuf::from("/tmp/work/Flyer.psd"))],
        "the shown part removes its own row's file"
    );
}

/// A list that is a page's own section (`heading_sections`) shows its heading taller than the panel section's
/// heading of the default list, so a page's section reads at the page's heading size.
#[trial]
fn a_heading_section_list_shows_a_taller_heading_than_the_default() {
    let heading_height = |page: bool| {
        let files = vec![RecentFile::new("/tmp/work/Poster.psd", "Poster.psd")];
        let mut fixture = Fixture::new(move |ui| {
            let list = RecentList::new(&files).heading("Presentations");
            let _ = if page { list.heading_sections() } else { list }.show(ui);
        });
        fixture.room(egui::Vec2::new(700.0, 500.0));
        fixture.settle();
        fixture.texts().iter().find(|run| run.text == "Presentations").map_or(0.0, |run| run.rect.height())
    };
    let (panel, page) = (heading_height(false), heading_height(true));
    assert!(panel > 0.0, "the heading shows by default");
    assert!(page > panel, "the page section's heading is taller than the panel section's: {page} against {panel}");
}

/// A list that always shows remove keeps every row's remove part in one end column: a row with a note ("(missing)")
/// shows the note before its remove part, not between the part and the row's end.
#[trial]
fn an_always_shown_remove_keeps_one_end_column_past_a_rows_note() {
    let files = vec![RecentFile::new("/tmp/work/Poster.psd", "Poster.psd").note("(missing)"), RecentFile::new("/tmp/work/Flyer.psd", "Flyer.psd")];
    let mut fixture = Fixture::new(move |ui| {
        let _ = RecentList::new(&files).remove(RecentRemove::Always).show(ui);
    });
    fixture.room(egui::Vec2::new(700.0, 500.0));
    fixture.settle();
    let removes: Vec<Target> = fixture
        .by_role(Role::BUTTON)
        .into_iter()
        .filter(|button| fixture.tree().name_of(button.node).is_some_and(|name| name.starts_with("Remove")))
        .collect();
    let of = |file: &str| {
        let row = recent_row(&fixture, file).expect("the row shows");
        removes.iter().find(|button| row.rect.contains(button.center())).expect("the row has its remove part").rect
    };
    let (noted, plain) = (of("Poster.psd"), of("Flyer.psd"));
    assert!((noted.center().x - plain.center().x).abs() < 0.5, "both remove parts share the end column: {noted:?} and {plain:?}");
}

/// A recent file's menu offers Show in Folder exactly where the platform can reveal a file, and the menu key (off
/// macOS, which has none) and Shift+F10 open it from the focused card. The menu is told by "Clear Recent Files", which only the menu has: the
/// card's hover action carries "Remove from Recent" too.
#[trial]
fn the_recent_menu_offers_show_in_folder_where_the_platform_can_reveal() {
    const MENU_ONLY: &str = "Clear Recent Files";
    let (mut fixture, _log) = screen();
    let card = fixture.by_label("Poster.psd").expect("the card shows");
    fixture.click(&card).idle(2);
    let at = card.center();
    fixture.frame(vec![moved(at)]);
    fixture.frame(vec![secondary(at, true)]);
    fixture.frame(vec![secondary(at, false)]);
    fixture.idle(3);
    assert!(fixture.by_label(MENU_ONLY).is_some(), "a right click on a recent file opens its menu");
    assert_eq!(fixture.by_label("Show in Folder").is_some(), craft_platform::open::CAN_REVEAL);

    let keys: &[(Key, Modifiers)] =
        if cfg!(target_os = "macos") { &[(Key::F10, Modifiers::SHIFT)] } else { &[(Key::Menu, Modifiers::NONE), (Key::F10, Modifiers::SHIFT)] };
    for &(key, modifiers) in keys {
        fixture.key(Key::Escape, Modifiers::NONE).idle(3);
        assert!(fixture.by_label(MENU_ONLY).is_none(), "Escape closes the menu before {key:?}");
        let card = fixture.by_label("Poster.psd").expect("the card shows");
        fixture.click(&card).idle(2);
        fixture.key(key, modifiers).idle(3);
        assert!(fixture.by_label(MENU_ONLY).is_some(), "{key:?} with {modifiers:?} opens the focused card's menu");
    }
}

/// A start screen of `files` in `view`, in a room wide enough for the rail; every action goes to the log.
fn recent_screen(files: Vec<RecentFile>, view: RecentView) -> (Fixture, Log) {
    let log: Log = Rc::default();
    let seen = Rc::clone(&log);
    let (mut view, mut sort) = (view, RecentSort::Opened);
    let mut fixture = Fixture::new(move |ui| {
        let out = StartScreen::new(Bind::bound(&mut view), Bind::bound(&mut sort), &files).show(ui);
        seen.borrow_mut().extend(out.actions);
    });
    fixture.room(egui::Vec2::new(1100.0, 900.0)).settle();
    log.borrow_mut().clear();
    (fixture, log)
}

/// A card's remove action and a list row's revealed remove button ask to remove that file alone, and the recent menu's
/// Clear asks to clear the list.
#[trial]
fn a_recent_file_is_removed_from_its_card_or_row_and_the_menu_clears_them_all() {
    let files = || vec![RecentFile::new("/tmp/work/Poster.psd", "Poster.psd"), RecentFile::new("/tmp/work/Flyer.psd", "Flyer.psd")];
    let flyer = PathBuf::from("/tmp/work/Flyer.psd");

    let (mut grid, log) = recent_screen(files(), RecentView::Grid);
    let card = target(&grid, "Flyer.psd");
    grid.frame(vec![moved(card.center())]).idle(2);
    let remove = target(&grid, "Remove from Recent");
    grid.click(&remove).idle(2);
    assert_eq!(*log.borrow(), vec![StartAction::RemoveRecent(flyer.clone())], "the hovered card's action removes its file alone");

    let (mut list, log) = recent_screen(files(), RecentView::List);
    // A row is named by its name and its folder.
    let row = target(&list, "Flyer.psd, /tmp/work");
    list.frame(vec![moved(row.center())]).idle(2);
    let remove = target(&list, "Remove Flyer.psd from Recent");
    list.click(&remove).idle(2);
    assert_eq!(*log.borrow(), vec![StartAction::RemoveRecent(flyer)], "the row's remove button removes its file alone");

    log.borrow_mut().clear();
    let at = target(&list, "Poster.psd, /tmp/work").center();
    list.frame(vec![moved(at)]);
    list.frame(vec![secondary(at, true)]);
    list.frame(vec![secondary(at, false)]);
    list.idle(3);
    let clear = target(&list, "Clear Recent Files");
    list.click(&clear).idle(2);
    assert_eq!(*log.borrow(), vec![StartAction::ClearRecent], "the menu's Clear asks to clear the list");
}

/// In the list, a long name and a long folder path are cut short and end before the row's trailing detail, which shows
/// whole.
#[trial]
fn a_long_recent_name_and_folder_are_cut_before_the_detail() {
    let name = format!("{}.pdf", "Quarterly report final version ".repeat(10));
    let folder = format!("/{}", "A folder with a long name".repeat(8));
    let file = RecentFile::new(format!("{folder}/{name}"), name.clone()).note("7 pages");
    let (fixture, _) = recent_screen(vec![file], RecentView::List);
    let texts = fixture.texts();
    let Some(detail) = texts.iter().find(|text| text.text == "7 pages") else { panic!("the row shows its detail") };
    assert!(!detail.elided, "the detail shows whole");
    for whole in [&name, &folder] {
        let Some(text) = texts.iter().find(|text| text.text == *whole) else { panic!("the row shows {whole:?}") };
        assert!(text.elided, "{whole:?} is cut short");
        assert!(text.rect.right() <= detail.rect.left(), "{whole:?} ends before the detail: {:?}, {:?}", text.rect, detail.rect);
    }
}

/// The template's detail line; a tile with a detail is named "name, detail".
const TEMPLATE_DETAIL: &str = "210 × 297 mm";

/// How often the host section before Recent repeats its line. The line is one unwrapped run, so the section's least
/// width is wider than the room where the plain page has its rail beside.
const HOST_TEXT_REPEATS: usize = 14;

/// A start screen of one recent file, a template and a link, with `offers_new`; with `sections`, a host section before
/// Recent (labelled "Before", with a long line) and one after the built-in sections ("After").
fn host_screen(sections: bool, offers_new: bool) -> Fixture {
    let files = vec![RecentFile::new("/tmp/work/Poster.psd", "Poster.psd")];
    let templates = vec![Template::new("a4", "A4", TEMPLATE_DETAIL)];
    let links = vec![StartLink::url("Docs", None, "https://example.test/docs")];
    let (mut view, mut sort) = (RecentView::Grid, RecentSort::Opened);
    let mut fixture = Fixture::new(move |ui| {
        let mut start =
            StartScreen::new(Bind::bound(&mut view), Bind::bound(&mut sort), &files).templates(&templates).links(&links).offers_new(offers_new);
        if sections {
            start = start
                .section(StartPlace::BeforeRecent, |ui, _| {
                    let _ = Button::new("Before").show(ui);
                    let _ = Text::new("Before the recent files ".repeat(HOST_TEXT_REPEATS)).show(ui);
                })
                .section(StartPlace::AfterSections, |ui, _| {
                    let _ = Button::new("After").show(ui);
                });
        }
        let _ = start.show(ui);
    });
    fixture.room(egui::Vec2::new(1100.0, 2400.0)).settle();
    fixture
}

fn target(fixture: &Fixture, label: &str) -> Target {
    fixture.by_label(label).unwrap_or_else(|| panic!("{label} shows"))
}

/// Whether the rail's link stands beside the page: left of the recent card.
fn rail_beside(fixture: &Fixture) -> bool {
    target(fixture, "Docs").rect.max.x <= target(fixture, "Poster.psd").rect.min.x
}

/// Host sections sit at their place, count in the least width that decides whether the rail fits beside the page,
/// and `offers_new(false)` leaves out both New buttons with Open as the first Tab stop.
#[trial]
fn host_sections_sit_at_their_place_and_count_in_the_rail_decision() {
    let mut plain = host_screen(false, true);
    let mut hosted = host_screen(true, true);
    assert!(rail_beside(&plain), "the plain page has its rail beside it at 1100 points");
    assert!(!rail_beside(&hosted), "the host section's least width does not fit beside the rail at 1100 points");
    let after = target(&hosted, "After");
    assert!(target(&hosted, "Docs").rect.min.y >= after.rect.max.y, "without the rail the links follow the host sections");

    for fixture in [&mut plain, &mut hosted] {
        fixture.room(egui::Vec2::new(2600.0, 2400.0)).settle();
    }
    assert!(rail_beside(&hosted), "a room that holds the host section's least width has the rail beside the page");
    let before = target(&hosted, "Before");
    assert!(before.rect.max.y <= target(&hosted, "Poster.psd").rect.min.y, "BeforeRecent sits above Recent");
    let after = target(&hosted, "After");
    assert!(after.rect.min.y >= target(&hosted, &format!("A4, {TEMPLATE_DETAIL}")).rect.max.y, "AfterSections sits below Templates");

    let mut no_new = host_screen(false, false);
    assert!(no_new.by_label("New…").is_none(), "without New the page row has no New");
    no_new.room(egui::Vec2::new(2600.0, 2400.0)).settle();
    assert!(rail_beside(&no_new), "the wide room has the rail");
    assert!(no_new.by_label("New…").is_none(), "without New the rail has no New");
    no_new.key(Key::Tab, Modifiers::NONE).idle(2);
    let open = target(&no_new, "Open…");
    assert!(no_new.tree().focused_key() == open.node, "Open is the first Tab stop");
}

type Pins = Rc<RefCell<Vec<PinnedFolder>>>;

/// The notes a pending and an unavailable folder show, as the screen's words give them.
type Notes = Rc<RefCell<Vec<String>>>;

/// A start screen of the pinned folders the test holds, read every pass, in a room tall enough for all of them. The
/// notes are the screen's own words for a pending and an unavailable folder.
fn pinned_screen(folders: Vec<PinnedFolder>) -> (Fixture, Log, Pins, Notes) {
    let log: Log = Rc::default();
    let seen = Rc::clone(&log);
    let pins: Pins = Rc::new(RefCell::new(folders));
    let held = Rc::clone(&pins);
    let notes: Notes = Rc::default();
    let words_seen = Rc::clone(&notes);
    let (mut view, mut sort) = (RecentView::Grid, RecentSort::Opened);
    let mut fixture = Fixture::new(move |ui| {
        let folders = held.borrow().clone();
        let env = Env::of(ui);
        let words = env.words::<ShellWords>();
        *words_seen.borrow_mut() =
            [&words.looking_for_files, &words.folder_unavailable].map(|word| env.view().resolve(word).as_str().to_owned()).to_vec();
        let out = StartScreen::new(Bind::bound(&mut view), Bind::bound(&mut sort), &[]).pinned(&folders).show(ui);
        seen.borrow_mut().extend(out.actions);
    });
    fixture.room(egui::Vec2::new(1100.0, 2400.0)).settle();
    log.borrow_mut().clear();
    (fixture, log, pins, notes)
}

fn file_name(n: usize) -> String {
    format!("File {n}.pdf")
}

/// A listed folder shows its first files and a More row; the app's `expanded` and `folded` decide what shows, and
/// the More row, the disclosure keys and a file row report what the app does.
#[trial]
fn a_listed_pinned_folder_folds_shows_more_and_opens_its_files() {
    let work = PathBuf::from("/tmp/Work");
    let count = PINNED_FILES_SHOWN + 2;
    let files = (0..count).map(|n| PinnedFile::new(work.join(file_name(n)), file_name(n))).collect();
    let folders = vec![
        PinnedFolder::new(&work, "Work").listing(FolderListing::Listed { files, total: count }),
        PinnedFolder::new("/tmp/Inbox", "Inbox").listing(FolderListing::Pending),
        PinnedFolder::new("/mnt/Gone", "Gone").listing(FolderListing::Unavailable),
        PinnedFolder::new("/tmp/Empty", "Empty").listing(FolderListing::Listed { files: Vec::new(), total: 0 }),
    ];
    let (mut fixture, log, pins, notes) = pinned_screen(folders);

    for n in 0..count {
        assert_eq!(fixture.by_label(&file_name(n)).is_some(), n < PINNED_FILES_SHOWN, "only the first {PINNED_FILES_SHOWN} files show: {n}");
    }
    let painted = |fixture: &Fixture, text: &str| fixture.texts().iter().any(|painted| painted.text == text);
    // Owned: the screen writes the notes again in every pass, and a borrow held across the frames below would panic it.
    let notes = notes.borrow().clone();
    assert!(painted(&fixture, &notes[0]), "a pending folder says it is still listing");
    assert!(painted(&fixture, &notes[1]), "an unavailable folder says so");

    let more = target(&fixture, "Show more");
    fixture.click(&more).idle(2);
    assert!(log.borrow().contains(&StartAction::ExpandPinned(work.clone())), "More asks to expand: {:?}", log.borrow());

    log.borrow_mut().clear();
    pins.borrow_mut()[0].expanded = true;
    fixture.settle();
    for n in 0..count {
        assert!(fixture.by_label(&file_name(n)).is_some(), "an expanded folder lists every file: {n}");
    }
    let less = target(&fixture, "Show less");
    fixture.click(&less).idle(2);
    assert!(log.borrow().contains(&StartAction::ExpandPinned(work.clone())), "Show less reports the same toggle: {:?}", log.borrow());

    log.borrow_mut().clear();
    let last = target(&fixture, &file_name(count - 1));
    fixture.click(&last).idle(2);
    assert!(log.borrow().contains(&StartAction::OpenPinnedFile(work.join(file_name(count - 1)))), "a file row opens its file: {:?}", log.borrow());

    // Left on the open heading is the disclosure's close.
    // A folder row is named by its name and its path.
    let heading_name = format!("Work, {}", work.display());
    let heading = target(&fixture, &heading_name);
    fixture.click(&heading).idle(2);
    log.borrow_mut().clear();
    fixture.key(Key::ArrowLeft, Modifiers::NONE).idle(2);
    assert_eq!(*log.borrow(), vec![StartAction::FoldPinned(work.clone())], "the disclosure asks the app to fold the folder");

    pins.borrow_mut()[0].folded = true;
    fixture.settle();
    assert!((0..count).all(|n| fixture.by_label(&file_name(n)).is_none()), "a folded folder shows no file row");
    assert!(fixture.by_label("Show less").is_none(), "a folded folder shows no More row");
    assert!(fixture.by_label(&heading_name).is_some(), "a folded folder keeps its heading");

    // Every folder the app lists folds, one with no files too.
    let empty = target(&fixture, "Empty, /tmp/Empty");
    fixture.click(&empty).idle(2);
    log.borrow_mut().clear();
    fixture.key(Key::ArrowLeft, Modifiers::NONE).idle(2);
    assert_eq!(*log.borrow(), vec![StartAction::FoldPinned(PathBuf::from("/tmp/Empty"))], "an empty folder's disclosure folds it");
}

/// A start screen of one recent file and one pinned folder in a wide room, with `pdfcraft` turning on PdfCraft's
/// look (`pinned_first`, `heading_sections`); every action goes to the log.
fn folders_screen(pdfcraft: bool) -> (Fixture, Log) {
    let log: Log = Rc::default();
    let seen = log.clone();
    let files = vec![RecentFile::new("/tmp/work/Poster.psd", "Poster.psd")];
    let folders = vec![PinnedFolder::new("/tmp/Work", "Work")];
    let mut fixture = Fixture::new(move |ui| {
        let (mut view, mut sort) = (RecentView::List, RecentSort::Opened);
        let screen = StartScreen::new(Bind::bound(&mut view), Bind::bound(&mut sort), &files).pinned(&folders);
        let screen = if pdfcraft { screen.pinned_first().heading_sections() } else { screen };
        seen.borrow_mut().extend(screen.show(ui).actions);
    });
    fixture.room(egui::Vec2::new(1100.0, 700.0)).settle();
    (fixture, log)
}

/// The top of the first painted run reading `text`.
fn text_top(fixture: &Fixture, text: &str) -> Option<f32> {
    fixture.texts().iter().find(|run| run.text == text).map(|run| run.rect.min.y)
}

/// Upstream's start screen by default: the pinned folders follow the recent files, and the Recent heading has no
/// Clear button.
#[trial]
fn recent_comes_before_folders_and_has_no_clear_button_by_default() {
    let (fixture, _) = folders_screen(false);
    let pinned = text_top(&fixture, "Pinned Folders").expect("the pinned folders heading");
    let recent = text_top(&fixture, "Recent").expect("the recent heading");
    assert!(recent < pinned, "the recent files ({recent}) come before the folders ({pinned})");
    assert!(fixture.by_label("Clear").is_none(), "no Clear button by default");
}

/// With `pinned_first` and `heading_sections` (PdfCraft's look) the pinned folders stand above the recent files, as
/// production's Folders section does, and the Recent heading carries a Clear button that asks the app to clear the
/// list.
#[trial]
fn folders_come_before_recent_and_recent_has_a_clear_button() {
    let (mut fixture, log) = folders_screen(true);
    let pinned = text_top(&fixture, "Pinned Folders").expect("the pinned folders heading");
    let recent = text_top(&fixture, "Recent").expect("the recent heading");
    assert!(pinned < recent, "the folders ({pinned}) come before the recent files ({recent})");
    let clear = fixture.by_label("Clear").expect("the Recent heading's Clear button");
    fixture.click(&clear).idle(2);
    assert!(log.borrow().iter().any(|action| matches!(action, StartAction::ClearRecent)), "Clear asks the app to clear the list");
}

/// An app that opens files from its title bar leaves Open out of the page (`offers_open(false)`); the page's empty
/// room still asks for Open on a double click, and with `heading_sections` the section headings are the heading role,
/// not the panel's emphasised body text.
#[trial]
fn open_can_be_left_out_and_the_headings_are_page_headings() {
    let log: Log = Rc::default();
    let seen = Rc::clone(&log);
    let files = vec![RecentFile::new("/tmp/work/Poster.psd", "Poster.psd")];
    let (mut view, mut sort) = (RecentView::Grid, RecentSort::Opened);
    let mut fixture = Fixture::new(move |ui| {
        let out =
            StartScreen::new(Bind::bound(&mut view), Bind::bound(&mut sort), &files).offers_new(false).offers_open(false).heading_sections().show(ui);
        seen.borrow_mut().extend(out.actions);
    });
    fixture.room(egui::Vec2::new(1100.0, 700.0)).settle();
    assert!(fixture.by_label("Open…").is_none(), "no Open button on the page");
    assert!(fixture.by_label("Poster.psd").is_some(), "the page still lists its recent files");
    let texts = fixture.texts();
    let recent = texts.iter().find(|run| run.text == "Recent").expect("the Recent heading");
    let file = texts.iter().find(|run| run.text == "Poster.psd").expect("a card's name");
    assert!(recent.rect.height() > file.rect.height(), "the heading is larger than card text: {:?} against {:?}", recent.rect, file.rect);
}

/// The height of the Recent heading's run, with or without `heading_sections`.
fn recent_heading_height(heading_sections: bool) -> f32 {
    let files = vec![RecentFile::new("/tmp/work/Poster.psd", "Poster.psd")];
    let (mut view, mut sort) = (RecentView::Grid, RecentSort::Opened);
    let mut fixture = Fixture::new(move |ui| {
        let screen = StartScreen::new(Bind::bound(&mut view), Bind::bound(&mut sort), &files);
        let _ = if heading_sections { screen.heading_sections() } else { screen }.show(ui);
    });
    fixture.room(egui::Vec2::new(1100.0, 700.0)).settle();
    fixture.texts().iter().find(|run| run.text == "Recent").map_or(0.0, |run| run.rect.height())
}

/// By default the section titles are upstream's plain section titles; `heading_sections` makes them page headings,
/// larger than the default titles.
#[trial]
fn section_titles_are_plain_by_default_and_headings_when_asked() {
    let (plain, heading) = (recent_heading_height(false), recent_heading_height(true));
    assert!(plain > 0.0, "the Recent title shows by default");
    assert!(heading > plain, "the heading ({heading}) is larger than the plain title ({plain})");
}

/// An app may name the pinned folders section itself (`pinned_title`), in place of the built-in "Pinned Folders".
#[trial]
fn the_pinned_section_takes_the_apps_title() {
    let files = vec![RecentFile::new("/tmp/work/Poster.psd", "Poster.psd")];
    let folders = vec![PinnedFolder::new("/tmp/Work", "Work")];
    let (mut view, mut sort) = (RecentView::List, RecentSort::Opened);
    let mut fixture = Fixture::new(move |ui| {
        let _ = StartScreen::new(Bind::bound(&mut view), Bind::bound(&mut sort), &files).pinned(&folders).pinned_title("Folders").show(ui);
    });
    fixture.room(egui::Vec2::new(1100.0, 700.0)).settle();
    assert!(fixture.texts().iter().any(|run| run.text == "Folders"), "the app's title heads the section");
    assert!(!fixture.texts().iter().any(|run| run.text == "Pinned Folders"), "the built-in word is replaced");
}

/// An app may name the recent files itself (`recent_title`), in place of the built-in "Recent", on a Column page and
/// over the list view; the title also names the list.
#[trial]
fn the_recent_section_takes_the_apps_title() {
    for layout in [StartLayout::Column, StartLayout::default()] {
        let files = vec![RecentFile::new("/tmp/work/Poster.psd", "Poster.psd")];
        let (mut view, mut sort) = (RecentView::List, RecentSort::Opened);
        let mut fixture = Fixture::new(move |ui| {
            let _ = StartScreen::new(Bind::bound(&mut view), Bind::bound(&mut sort), &files).layout(layout).recent_title("Recent Files").show(ui);
        });
        fixture.room(egui::Vec2::new(1100.0, 700.0)).settle();
        assert!(fixture.texts().iter().any(|run| run.text == "Recent Files"), "the app's title heads the section in {layout:?}");
        assert!(!fixture.texts().iter().any(|run| run.text == "Recent"), "the built-in word is replaced in {layout:?}");
        let list = fixture
            .by_role(Role::LIST_BOX)
            .into_iter()
            .chain(fixture.by_role(Role::LIST))
            .find(|list| fixture.tree().name_of(list.node) == Some("Recent Files"));
        assert!(list.is_some(), "the app's title names the list in {layout:?}");
    }
}

#[trial]
fn a_column_recent_view_switch_keeps_the_same_files_and_open_actions() {
    let files = [RecentFile::new("/tmp/work/Poster.psd", "Poster.psd"), RecentFile::new("/tmp/work/Flyer.psd", "Flyer.psd")];
    let mut view = RecentView::List;
    let log: Log = Rc::default();
    let actions = Rc::clone(&log);
    let mut fixture = Fixture::new(move |ui| {
        let out = StartScreen::column_with_recent_views(&mut view, &files).offers_new(false).offers_open(false).show(ui);
        actions.borrow_mut().extend(out.actions);
    });
    let catalog = AppCatalog::new(Vec::new(), 0).unwrap().replace_defaults("startRecent.remove", vec![Binding::parse("F18").unwrap()]);
    fixture.commands(CommandInput::new().catalog(catalog)).room(egui::Vec2::new(1100.0, 800.0)).settle();
    let row = target(&fixture, "Poster.psd, /tmp/work");
    let grid = target(&fixture, "Grid");
    assert_eq!(fixture.tree().role_of(grid.node), Some(Role::RADIO_BUTTON));
    let focused = |fixture: &Fixture| fixture.focused_stop().and_then(|(_, part)| part).and_then(|part| part.index);
    fixture.key(Key::Tab, Modifiers::NONE).settle();
    assert_eq!(focused(&fixture), Some(1), "Tab focuses the selected List segment");
    fixture.key(Key::ArrowLeft, Modifiers::NONE).settle();
    assert_eq!(focused(&fixture), Some(0), "Left moves focus to Grid");
    fixture.key(Key::Space, Modifiers::NONE).settle();
    let card = target(&fixture, "Poster.psd");
    assert!(card.rect.height() > row.rect.height());
    assert_eq!(focused(&fixture), Some(0), "the view switch keeps keyboard focus");
    fixture.click(&card).settle();
    let path = PathBuf::from("/tmp/work/Poster.psd");
    assert_eq!(log.borrow_mut().drain(..).collect::<Vec<_>>(), [StartAction::OpenRecent(path.clone())]);
    fixture.key(Key::F18, Modifiers::NONE).settle();
    assert_eq!(log.borrow_mut().drain(..).collect::<Vec<_>>(), [StartAction::RemoveRecent(path.clone())]);
    fixture.key(Key::Delete, Modifiers::NONE).settle();
    assert_eq!(log.borrow_mut().drain(..).collect::<Vec<_>>(), [StartAction::RemoveRecent(path)]);
    fixture.key(Key::Tab, Modifiers::SHIFT).settle();
    assert_eq!(focused(&fixture), Some(0), "Shift+Tab returns keyboard focus to Grid");
    fixture.key(Key::F18, Modifiers::NONE).settle();
    assert_eq!(&*log.borrow(), &[], "The remove shortcut leaves the files alone on the view switch");
    fixture.key(Key::Delete, Modifiers::NONE).settle();
    assert_eq!(&*log.borrow(), &[], "Delete on the view switch leaves the files alone");
    assert!(fixture.by_label("Poster.psd").is_some(), "Delete leaves Grid selected");
    let list = target(&fixture, "List");
    fixture.click(&list).settle();
    assert!(target(&fixture, "Poster.psd, /tmp/work").rect.height() < card.rect.height());
    assert!(fixture.by_label("Flyer.psd, /tmp/work").is_some());
}

/// The painted recent rows of `files` on a Column page with `rows`, the accent text color of the page's theme, and the
/// fixture, in a 1600 by 900 room.
fn column_rows(files: Vec<RecentFile>, rows: RecentRows) -> (Fixture, Rc<RefCell<egui::Color32>>, Log) {
    let accent = Rc::new(RefCell::new(egui::Color32::TRANSPARENT));
    let seen_accent = Rc::clone(&accent);
    let log: Log = Rc::default();
    let seen = Rc::clone(&log);
    let mut fixture = Fixture::new(move |ui| {
        *seen_accent.borrow_mut() = egui::Color32::from(craft_theme::Srgba::from(Env::of(ui).tokens.color.accent.text));
        let (mut view, mut sort) = (RecentView::Grid, RecentSort::Opened);
        let out = StartScreen::new(Bind::bound(&mut view), Bind::bound(&mut sort), &files)
            .layout(StartLayout::Column)
            .title("Welcome")
            .recent_rows(rows)
            .show(ui);
        seen.borrow_mut().extend(out.actions);
    });
    fixture.room(egui::Vec2::new(1600.0, 900.0)).settle();
    log.borrow_mut().clear();
    (fixture, accent, log)
}

/// The color of the run `text` the frame draws inside `within`.
fn ink_in(fixture: &mut Fixture, text: &str, within: egui::Rect) -> Option<egui::Color32> {
    fixture.frame_shapes().iter().find_map(|shape| match shape {
        egui::Shape::Text(shown) if shown.galley.text() == text && within.contains(shown.pos) => {
            shown.galley.job.sections.first().map(|section| section.format.color)
        }
        _ => None,
    })
}

/// `RecentRows::OneLine` draws each recent file on one line: a row shorter than the two-line row, the folder after the
/// name on the name's line, the name in the accent ink and the folder in the two-line row's detail ink, at rest and
/// once the row is selected. The row keeps the two-line row's name and still opens its file on a click.
#[trial]
fn one_line_recent_rows_put_the_folder_beside_the_accent_name() {
    let files = || vec![RecentFile::new("/tmp/work/Poster.psd", "Poster.psd"), RecentFile::new("/tmp/work/Flyer.psd", "Flyer.psd")];
    let (mut two, _, _) = column_rows(files(), RecentRows::TwoLines);
    let (mut one, accent, log) = column_rows(files(), RecentRows::OneLine);
    let (tall, short) = (target(&two, "Poster.psd, /tmp/work").rect, target(&one, "Poster.psd, /tmp/work").rect);
    assert!(short.height() < tall.height(), "a one-line row ({short:?}) is shorter than a two-line row ({tall:?})");
    let flyer = target(&one, "Flyer.psd, /tmp/work").rect;
    assert!(flyer.top() >= short.bottom() - 0.5, "the rows do not overlap: {short:?} {flyer:?}");
    let runs = one.texts();
    let in_row = |text: &str| runs.iter().find(|run| run.text == text && short.contains(run.rect.center())).map(|run| run.rect);
    let (name, folder) = (in_row("Poster.psd").expect("the name shows"), in_row("/tmp/work").expect("the folder shows in the row"));
    assert!(folder.left() > name.right(), "the folder follows the name: {name:?} {folder:?}");
    assert!(folder.center().y > name.top() && folder.center().y < name.bottom(), "the folder is on the name's line: {name:?} {folder:?}");

    let accent = *accent.borrow();
    assert_eq!(ink_in(&mut one, "Poster.psd", short), Some(accent), "the name is in the accent ink");
    let detail = ink_in(&mut two, "/tmp/work", tall).expect("the two-line row draws its folder");
    assert_eq!(ink_in(&mut one, "/tmp/work", short), Some(detail), "at rest the folder is in the detail ink");

    // A click selects the row: its folder takes the selected row's detail ink, as the two-line row's does.
    let row = target(&one, "Poster.psd, /tmp/work");
    one.click(&row).idle(2);
    assert!(log.borrow().contains(&StartAction::OpenRecent(PathBuf::from("/tmp/work/Poster.psd"))), "a click opens the file: {:?}", log.borrow());
    let row = target(&two, "Poster.psd, /tmp/work");
    two.click(&row).idle(2);
    let selected = ink_in(&mut two, "/tmp/work", tall).expect("the selected two-line row draws its folder");
    assert_eq!(ink_in(&mut one, "/tmp/work", short), Some(selected), "a selected row's folder is in the selected detail ink");
}

/// The time the column tables count ages from.
const NOW: i64 = 1_800_000_000;

/// A start screen's list view of two recent files in `RecentRows::Columns`, in `sort` order: Zebra.psd, opened an hour
/// ago, with no format of its own; and Apple.tif, opened three days ago, a "TIFF" of 77 KB. Every action goes to the log.
fn column_table(sort: RecentSort) -> (Fixture, Log) {
    let log: Log = Rc::default();
    let seen = Rc::clone(&log);
    let files = vec![
        RecentFile::new("/tmp/work/Zebra.psd", "Zebra.psd").opened(NOW - 3_600).size(5 * 1024 * 1024),
        RecentFile::new("/tmp/work/Apple.tif", "Apple.tif").opened(NOW - 3 * 86_400).kind("TIFF").size(77 * 1024),
    ];
    let (mut view, mut sort) = (RecentView::List, sort);
    let mut fixture = Fixture::new(move |ui| {
        let out = StartScreen::new(Bind::bound(&mut view), Bind::bound(&mut sort), &files).recent_rows(RecentRows::Columns).now(NOW).show(ui);
        seen.borrow_mut().extend(out.actions);
    });
    fixture.room(egui::Vec2::new(1100.0, 700.0)).settle();
    log.borrow_mut().clear();
    (fixture, log)
}

/// The column headers, left to right, with their names.
fn column_headers(fixture: &Fixture) -> Vec<(String, Target)> {
    let mut headers: Vec<(String, Target)> = fixture
        .by_role(Role::COLUMN_HEADER)
        .into_iter()
        .filter_map(|header| fixture.tree().name_of(header.node).map(|name| (name.to_owned(), header)))
        .collect();
    headers.sort_by(|a, b| a.1.rect.left().total_cmp(&b.1.rect.left()));
    headers
}

/// The painted run `text`.
fn run(fixture: &Fixture, text: &str) -> egui::Rect {
    fixture.texts().iter().find(|run| run.text == text).map(|run| run.rect).unwrap_or_else(|| panic!("{text} is drawn"))
}

/// `RecentRows::Columns` heads the list with Name, Type, Recent and Size, and puts each file's format, age and size
/// under their headers on its name's line: the name without its extension, the app's format or else the extension in
/// capitals, how long ago it opened, and its size. Last Opened puts the newest first and marks the Recent header
/// descending; Name marks the Name header instead. A click still opens a file and its revealed remove part removes it.
#[trial]
fn column_rows_show_type_recent_and_size_under_their_headers() {
    let (mut fixture, log) = column_table(RecentSort::Opened);
    let headers = column_headers(&fixture);
    let names: Vec<&str> = headers.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(names, ["Name", "Type", "Recent", "Size"], "the header names the columns in reading order");
    let header = |name: &str| headers.iter().find(|(held, _)| held == name).map(|(_, header)| header.rect).expect("the header shows");

    let (zebra, apple) = (run(&fixture, "Zebra"), run(&fixture, "Apple"));
    assert!(zebra.bottom() <= apple.top(), "the file opened last comes first: {zebra:?} {apple:?}");
    assert!(!fixture.texts().iter().any(|run| run.text == "Zebra.psd"), "the name shows without its extension");
    let under = |column: &str, row: egui::Rect| {
        let span = header(column);
        fixture
            .texts()
            .iter()
            .filter(|run| run.rect.center().x > span.left() && run.rect.center().x < span.right())
            .filter(|run| run.rect.center().y > row.top() && run.rect.center().y < row.bottom())
            .map(|run| run.text.clone())
            .collect::<Vec<_>>()
    };
    assert!(under("Type", apple).contains(&"TIFF".to_owned()), "the app's format names the type: {:?}", under("Type", apple));
    assert!(under("Type", zebra).contains(&"PSD".to_owned()), "without one the extension does: {:?}", under("Type", zebra));
    for column in ["Recent", "Size"] {
        for row in [zebra, apple] {
            assert!(!under(column, row).is_empty(), "{column} has a value on the row at {row:?}");
        }
    }
    assert_ne!(under("Recent", zebra), under("Recent", apple), "the ages differ with the times the files opened");
    assert_ne!(under("Size", zebra), under("Size", apple), "the sizes differ with the files'");

    let sort_of = |fixture: &Fixture, name: &str| {
        column_headers(fixture).into_iter().find(|(held, _)| held == name).and_then(|(_, header)| fixture.tree().sort_of(header.node))
    };
    assert_eq!(sort_of(&fixture, "Recent"), Some(true), "Last Opened marks the Recent header newest first");
    assert_eq!(sort_of(&fixture, "Name"), None, "only the sorted column is marked");

    fixture.click_at(apple.center()).idle(2);
    assert!(log.borrow().contains(&StartAction::OpenRecent(PathBuf::from("/tmp/work/Apple.tif"))), "a click opens the file: {:?}", log.borrow());
    log.borrow_mut().clear();
    fixture.frame(vec![moved(zebra.center())]).idle(2);
    let remove = target(&fixture, "Remove Zebra.psd from Recent");
    fixture.click(&remove).idle(2);
    assert!(log.borrow().contains(&StartAction::RemoveRecent(PathBuf::from("/tmp/work/Zebra.psd"))), "the remove part removes: {:?}", log.borrow());

    let (by_name, _) = column_table(RecentSort::Name);
    assert!(run(&by_name, "Apple").bottom() <= run(&by_name, "Zebra").top(), "Name sorts by name");
    assert_eq!(sort_of(&by_name, "Name"), Some(false), "Name marks the Name header");
    assert_eq!(sort_of(&by_name, "Recent"), None, "and not the Recent header");
}

/// The column table's header has no menu of its own, and a right-click on it opens no file's menu even after a row has
/// had one.
#[trial]
fn a_right_click_on_a_column_header_opens_no_menu() {
    let (mut fixture, _) = column_table(RecentSort::Opened);
    let right_click = |fixture: &mut Fixture, at: egui::Pos2| {
        fixture.frame(vec![moved(at)]).frame(vec![secondary(at, true)]).frame(vec![secondary(at, false)]).idle(2);
    };
    let row = run(&fixture, "Apple").center();
    right_click(&mut fixture, row);
    assert!(fixture.by_label("Clear Recent Files").is_some(), "a row has the recent menu");
    fixture.key(Key::Escape, Modifiers::NONE).idle(2);
    let header = column_headers(&fixture).into_iter().find(|(name, _)| name == "Type").expect("the header shows").1.rect;
    right_click(&mut fixture, header.center());
    assert!(fixture.by_label("Clear Recent Files").is_none(), "no recent menu on the header");
    assert!(fixture.by_label("Reset Columns").is_none(), "and no header menu");
}

/// The column table orders Name by the names it shows, takes the extension as the type where the app's is blank, takes
/// no type from a dot that starts no extension, and keeps the Name column wide in a narrow room.
#[trial]
fn column_rows_order_and_split_names_as_shown() {
    let files: Vec<RecentFile> = ["Report 2.psd", "Report.psd", "Dr. Smith notes"]
        .into_iter()
        .map(|name| RecentFile::new(format!("/tmp/work/{name}"), name).kind(" "))
        .collect();
    let (mut view, mut sort) = (RecentView::List, RecentSort::Name);
    let mut fixture = Fixture::new(move |ui| {
        let _ = StartScreen::new(Bind::bound(&mut view), Bind::bound(&mut sort), &files).recent_rows(RecentRows::Columns).show(ui);
    });
    fixture.room(egui::Vec2::new(1100.0, 700.0)).settle();
    assert!(run(&fixture, "Report").bottom() <= run(&fixture, "Report 2").top(), "ascending by the name shown");
    assert_eq!(fixture.texts().iter().filter(|run| run.text == "PSD").count(), 4, "a blank format gives way to the extension");
    let _ = run(&fixture, "Dr. Smith notes");

    let name_width =
        |fixture: &Fixture| column_headers(fixture).into_iter().find(|(name, _)| name == "Name").expect("the header shows").1.rect.width();
    fixture.room(egui::Vec2::new(360.0, 700.0)).settle();
    let headers = column_headers(&fixture);
    let recent = headers.iter().find(|(name, _)| name == "Recent").expect("the header shows").1.rect.width();
    assert!(name_width(&fixture) > recent, "Name is not squeezed below the other columns: {} {recent}", name_width(&fixture));
}

/// `StartScreen::recent_type_badges` shows a recent card's name without its extension and the extension in capitals on
/// a badge that names the file type to assistive technology. Without it the card shows the whole name and no badge.
#[trial]
fn recent_cards_can_badge_the_extension() {
    for badges in [false, true] {
        let files = vec![RecentFile::new("/tmp/work/Poster.psd", "Poster.psd")];
        let (mut view, mut sort) = (RecentView::Grid, RecentSort::Opened);
        let mut fixture = Fixture::new(move |ui| {
            let screen = StartScreen::new(Bind::bound(&mut view), Bind::bound(&mut sort), &files);
            let _ = if badges { screen.recent_type_badges() } else { screen }.show(ui);
        });
        fixture.room(egui::Vec2::new(1100.0, 700.0)).settle();
        let drawn = |text: &str| fixture.texts().iter().any(|run| run.text == text);
        assert_eq!(drawn("Poster"), badges, "the name without its extension shows with badges ({badges})");
        assert_eq!(drawn("Poster.psd"), !badges, "the whole name shows without badges ({badges})");
        assert_eq!(drawn("PSD"), badges, "the badge shows the extension in capitals ({badges})");
        let named = fixture.tree().keys().into_iter().any(|key| fixture.tree().name_of(key).is_some_and(|name| name.contains("File type: PSD")));
        assert_eq!(named, badges, "the badge's file type is part of the card's accessible name ({badges})");
    }
}

/// Badged cards drop the extension from the name, so Name orders them by what they show.
#[trial]
fn badged_cards_order_by_the_name_shown() {
    let files: Vec<RecentFile> = ["Report 2.psd", "Report.psd"].into_iter().map(|name| RecentFile::new(format!("/tmp/work/{name}"), name)).collect();
    let (mut view, mut sort) = (RecentView::Grid, RecentSort::Name);
    let mut fixture = Fixture::new(move |ui| {
        let _ = StartScreen::new(Bind::bound(&mut view), Bind::bound(&mut sort), &files).recent_type_badges().show(ui);
    });
    fixture.room(egui::Vec2::new(1100.0, 700.0)).settle();
    let (report, second) = (run(&fixture, "Report"), run(&fixture, "Report 2"));
    assert!(report.right() <= second.left(), "ascending by the name shown: {report:?} {second:?}");
}

/// The textured meshes a frame paints inside `within`: each one's texture and texture coordinates.
fn textures_in(shapes: &[egui::Shape], within: egui::Rect, out: &mut Vec<(egui::TextureId, Vec<[u32; 2]>)>) {
    for shape in shapes {
        match shape {
            egui::Shape::Vec(inner) => textures_in(inner, within, out),
            egui::Shape::Mesh(mesh) if mesh.texture_id != egui::TextureId::default() && within.contains(mesh.calc_bounds().center()) => {
                out.push((mesh.texture_id, mesh.vertices.iter().map(|vertex| [vertex.uv.x.to_bits(), vertex.uv.y.to_bits()]).collect()));
            }
            _ => {}
        }
    }
}

/// A two-line recent row whose file has no picture draws the list's `icon` on its thumbnail tile, and the `file` icon
/// when the list names none.
#[trial]
fn a_recent_row_without_a_picture_draws_the_lists_icon_on_its_tile() {
    use craft_behavior::IconId;
    use craft_ui::primitives::textures::{FakeThumbSource, ThumbnailOptions, Thumbnails};
    use craft_ui::shell::ThumbKey;
    let files = |name: &str| vec![RecentFile::new(format!("/tmp/{name}/{name}.psd"), format!("{name}.psd"))];
    let (clock, plain) = (files("clock"), files("plain"));
    let source = FakeThumbSource::<ThumbKey>::new()
        .blank([ThumbKey::Recent(PathBuf::from("/tmp/clock/clock.psd")), ThumbKey::Recent(PathBuf::from("/tmp/plain/plain.psd"))]);
    let mut fixture = Fixture::new(move |ui| {
        let thumbnails = Thumbnails::<ThumbKey>::in_context(ui.ctx(), "recent-icon", ThumbnailOptions::new());
        ui.push_id("clock", |ui| {
            let _ = RecentList::new(&clock).heading("Clock").icon(IconId::new("clock")).thumbnails(&thumbnails, &source).show(ui);
        });
        ui.push_id("plain", |ui| {
            let _ = RecentList::new(&plain).heading("Plain").thumbnails(&thumbnails, &source).show(ui);
        });
    });
    fixture.room(egui::Vec2::new(700.0, 700.0)).settle();
    let (clock, plain) = (target(&fixture, "clock.psd, /tmp/clock").rect, target(&fixture, "plain.psd, /tmp/plain").rect);
    let shapes = fixture.frame_shapes();
    let (mut drawn_clock, mut drawn_plain) = (Vec::new(), Vec::new());
    textures_in(&shapes, clock, &mut drawn_clock);
    textures_in(&shapes, plain, &mut drawn_plain);
    assert!(!drawn_clock.is_empty() && !drawn_plain.is_empty(), "both tiles draw an icon: {drawn_clock:?} {drawn_plain:?}");
    assert_ne!(drawn_clock, drawn_plain, "the list's icon replaces the file icon on the tile");
}

fn home_screen(has_recent: bool) -> (Fixture, Log) {
    let log: Log = Rc::default();
    let seen = Rc::clone(&log);
    let files: Vec<_> = has_recent.then(|| RecentFile::new("/tmp/work/Poster.psd", "Poster.psd")).into_iter().collect();
    let links = [StartLink::command("Home", None, "window.home").selected(true), StartLink::url("Learn", None, "https://example.test/learn")];
    let footer = [
        StartLink::url("Website", None, "https://example.test"),
        StartLink::url("Discord", None, "https://example.test/chat"),
        StartLink::url("GitHub", None, "https://example.test/code"),
    ];
    let (mut view, mut sort) = (RecentView::Grid, RecentSort::Opened);
    let fixture = Fixture::new(move |ui| {
        let out = StartScreen::new(Bind::bound(&mut view), Bind::bound(&mut sort), &files)
            .links(&links)
            .home_layout("Photo app", &footer)
            .drop_hint("Drop an image")
            .show(ui);
        seen.borrow_mut().extend(out.actions);
    });
    (fixture, log)
}

/// Home shown in a dialog, whose body measures with no height limit: every part gets a finite place inside the dialog,
/// in a narrow window and a wide one.
#[trial]
fn the_home_screen_in_a_dialog_lays_out_inside_it() {
    use craft_ui::contract::{Props as _, ShowContainer as _};
    let links = [StartLink::url("Learn", None, "https://example.test/learn")];
    let (mut view, mut sort) = (RecentView::Grid, RecentSort::Opened);
    let mut fixture = Fixture::new(move |ui| {
        let _ = craft_ui::dialog::Dialog::new("Home").id_salt("home").modeless().resizable(true).show(ui, |ui, _| {
            StartScreen::new(Bind::bound(&mut view), Bind::bound(&mut sort), &[]).links(&links).home_layout("Photo app", &[]).show(ui)
        });
    });
    for room in [egui::vec2(700.0, 500.0), egui::vec2(1400.0, 900.0)] {
        fixture.room(room).settle();
        let dialog = fixture.by_role(Role::DIALOG).first().expect("the dialog shows").rect;
        for label in ["Photo app", "New…", "Open…"] {
            let part = fixture.by_label(label).unwrap_or_else(|| panic!("{label} shows in {room:?}")).rect;
            assert!(dialog.contains_rect(part), "{label} {part:?} lies inside the dialog {dialog:?} in {room:?}");
        }
    }
}

/// At a desktop width the navigation stays left of the recent files and the community links sit below it.
#[trial]
fn the_home_screen_places_navigation_to_the_left_of_recent_files() {
    let (mut fixture, _) = home_screen(true);
    fixture.room(egui::vec2(1100.0, 700.0)).settle();
    let rect = |label| fixture.by_label(label).expect(label).rect;
    let recent = rect("Recent");
    let new = rect("New…");
    let open = rect("Open…");
    assert!((new.width() - open.width()).abs() < 1.0);
    assert!(open.top() - new.bottom() >= 6.0, "New and Open have room between them");
    assert!(rect("Home").top() - open.bottom() >= 24.0, "the divider separates the actions from navigation");
    assert!(recent.left() - new.right() >= 36.0, "the rail is separated from the content");
    assert!(rect("Photo app").top() >= 54.0);
    assert!(recent.top() - rect("Photo app").bottom() >= 32.0, "the title rule has space above and below");
    for label in ["Home", "Learn", "Website", "Discord", "GitHub"] {
        let navigation = rect(label);
        assert!(navigation.right() < recent.left(), "{label} {navigation:?} must be left of Recent {recent:?}");
    }
    assert!(rect("Home").bottom() < rect("Learn").top());
    assert!(rect("Website").top() > fixture.shown().center().y);
    assert!(rect("Discord").top() - rect("Website").bottom() >= 6.0);
    assert!(rect("GitHub").top() - rect("Discord").bottom() >= 6.0);
}

/// The Home rail's links are rows as wide as the rail, as New and Open are, not inline links; the selected row (Home)
/// shows a bar at its leading edge and the others none.
#[trial]
fn the_home_rail_shows_its_links_as_rows_with_a_bar_on_the_selected_one() {
    use egui::{Shape, vec2};

    let (mut fixture, _) = home_screen(true);
    fixture.room(vec2(1100.0, 700.0)).settle();
    let new = fixture.by_label("New…").expect("New").rect;
    let rows: Vec<_> =
        ["Home", "Learn", "Website", "Discord", "GitHub"].into_iter().map(|label| (label, fixture.by_label(label).expect(label).rect)).collect();
    for (label, row) in &rows {
        assert!((row.width() - new.width()).abs() < 1.0, "{label} {row:?} is a row as wide as New {new:?}");
    }
    let rect = |label: &str| rows.iter().find(|(name, _)| *name == label).map(|(_, row)| *row).expect(label);
    // Upright lines at the rail's leading edge: the selected row's bar.
    let bars: Vec<_> = fixture
        .frame_shapes()
        .into_iter()
        .filter_map(|shape| match shape {
            Shape::LineSegment { points, .. } if (points[0].x - points[1].x).abs() < 0.5 && (points[0].x - new.left()).abs() <= 2.0 => Some(points),
            _ => None,
        })
        .collect();
    let on = |label| {
        let row = rect(label);
        bars.iter().any(|p| row.y_range().contains(p[0].y) && row.y_range().contains(p[1].y))
    };
    assert!(on("Home"), "the selected Home row has a bar at its leading edge: {bars:?}");
    for label in ["Learn", "Website", "Discord", "GitHub"] {
        assert!(!on(label), "{label} is not selected and has no bar: {bars:?}");
    }
}

/// A desktop Recent tile gives its picture and filename room while keeping the whole card clickable.
#[trial]
fn desktop_home_recent_cards_give_the_picture_and_caption_room() {
    use egui::{Shape, pos2, vec2};

    let (mut fixture, log) = home_screen(true);
    fixture.room(vec2(1100.0, 700.0)).settle();
    let card = fixture.by_label("Poster.psd").expect("the recent file shows").rect;
    let shapes = fixture.frame_shapes();
    let picture = shapes
        .iter()
        .find_map(|shape| match shape {
            Shape::Rect(shape)
                if card.contains_rect(shape.rect)
                    && shape.rect.width() > card.width() * 0.8
                    && shape.rect.width() < card.width() - 1.0
                    && shape.rect.height() > 100.0 =>
            {
                Some(shape.rect)
            }
            _ => None,
        })
        .expect("the tile paints an inset picture well");
    let caption = shapes
        .iter()
        .find_map(|shape| match shape {
            Shape::Text(text) if text.galley.text() == "Poster.psd" => Some(text.pos),
            _ => None,
        })
        .expect("the tile paints its filename");

    assert!((390.0..400.0).contains(&card.width()), "{card:?}");
    assert!(card.height() >= 285.0, "there is more vertical room: {card:?}");
    assert!(picture.left() - card.left() >= 8.0, "the picture has horizontal padding: {picture:?}");
    assert!(picture.top() - card.top() >= 8.0, "the picture has top padding: {picture:?}");
    assert!(caption.x - card.left() >= 8.0 && caption.y - picture.bottom() >= 8.0, "the filename has space: {caption:?}");

    log.borrow_mut().clear();
    fixture.click_at(pos2(card.left() + 3.0, card.top() + 3.0)).settle();
    assert_eq!(*log.borrow(), vec![StartAction::OpenRecent(PathBuf::from("/tmp/work/Poster.psd"))]);
}

/// A Home page asked to stand on the start page surface fills its room with `surface.page`, not the canvas surround, so
/// an app can change its pasteboard grey and keep its start page's.
#[trial]
fn a_home_page_on_the_start_page_fills_its_room_with_the_page_surface() {
    use craft_theme::ThemeId;
    use craft_ui::testing::Frames;
    use egui::{Color32, Shape, vec2};

    let backdrop = |on_page: bool| {
        let mut frames = Frames::new();
        // A theme whose start page grey differs from its canvas grey.
        frames.root(RootEnv::default().theme(ThemeId::parse("craft.vectorcraft-modern").expect("a valid id")).mode(craft_theme::Mode::Light));
        frames.screen(vec2(1100.0, 700.0));
        let (mut view, mut sort) = (RecentView::Grid, RecentSort::Opened);
        let (mut canvas, mut page) = (Color32::TRANSPARENT, Color32::TRANSPARENT);
        frames.record_paint();
        frames.frame(Vec::new(), |ui| {
            let colors = &Env::of(ui).tokens.color.surface;
            canvas = Color32::from(craft_theme::Srgba::from(colors.canvas));
            page = Color32::from(craft_theme::Srgba::from(colors.page));
            let screen = StartScreen::new(Bind::bound(&mut view), Bind::bound(&mut sort), &[]).home_layout("Photo app", &[]);
            let _ = if on_page { screen.on_start_page() } else { screen }.show(ui);
        });
        let mut paint = frames.take_paint().expect("the frame drew Home");
        paint.textures_delta.clear();
        let fill = paint
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                Shape::Rect(rect) if rect.rect.width() > 1000.0 && rect.rect.height() > 600.0 && rect.fill.a() != 0 => Some(rect.fill),
                _ => None,
            })
            .expect("a fill across the page's room");
        (fill, canvas, page)
    };
    let (surround, canvas, page) = backdrop(false);
    assert_ne!(canvas, page, "the theme's start page and canvas greys differ");
    assert_eq!(surround, canvas, "by default Home stands on the canvas surround");
    assert_eq!(backdrop(true).0, page, "asked to, Home stands on the start page surface");
}

/// The Home surround can have the same colour as ordinary separators. The title and drop card still need visible ink.
#[trial]
fn the_home_title_and_drop_card_keep_their_outlines_visible() {
    use craft_host::{AppInfo, Host};
    use craft_theme::{Mode, ThemeId};
    use craft_ui::runtime::env::{Env, RootEnv};
    use craft_ui::testing::Frames;
    use egui::{Color32, Shape, vec2};

    let ppp = 1.25;
    // PhotoCraft's Pro overrides give its start page another grey than its canvas.
    for (mode, on_page) in [(Mode::Light, false), (Mode::Dark, false), (Mode::Light, true), (Mode::Dark, true)] {
        let mut frames = Frames::new();
        let mut root = RootEnv::default().mode(mode);
        if on_page {
            frames.host(Arc::new(Host::builder(AppInfo { id: "photocraft", name: "Photo app", version: "0" }).build()));
            root = root.theme(ThemeId::parse("craft.pro").expect("a valid id"));
        }
        frames.root(root);
        frames.screen(vec2(1100.0, 700.0));
        frames.pixels_per_point(ppp);
        let (mut view, mut sort) = (RecentView::Grid, RecentSort::Opened);
        let mut backdrop = Color32::TRANSPARENT;
        frames.record_paint();
        frames.frame(Vec::new(), |ui| {
            let surface = Env::of(ui).tokens.color.surface;
            assert_eq!(surface.page != surface.canvas, on_page, "only PhotoCraft's start page has its own grey");
            backdrop = Color32::from(craft_theme::Srgba::from(if on_page { surface.page } else { surface.canvas }));
            let screen =
                StartScreen::new(Bind::bound(&mut view), Bind::bound(&mut sort), &[]).home_layout("Photo app", &[]).drop_hint("Drop an image");
            let _ = if on_page { screen.on_start_page() } else { screen }.show(ui);
        });
        let tree = frames.tree();
        let title =
            tree.keys().into_iter().find(|key| tree.name_of(*key) == Some("Photo app")).and_then(|key| tree.bounds_of(key)).expect("the Home title");
        let mut paint = frames.take_paint().expect("the frame drew Home");
        paint.textures_delta.clear();
        let rule = paint
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                Shape::LineSegment { points, stroke }
                    if (points[1].x - points[0].x) > 800.0 && (title.bottom()..title.bottom() + 32.0).contains(&points[0].y) =>
                {
                    Some(stroke)
                }
                _ => None,
            })
            .expect("a full-width title rule");
        assert!(rule.color.a() != 0 && rule.color != backdrop, "the title rule contrasts with the {mode:?} surround");
        assert!((rule.width * ppp - 1.0).abs() < 0.01);

        let card = paint
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                Shape::Rect(rect)
                    if (rect.rect.width() - 540.0).abs() < 1.0 && (rect.rect.height() - 200.0).abs() < 1.0 && !rect.stroke.is_empty() =>
                {
                    Some(rect)
                }
                _ => None,
            })
            .expect("the drop card has an outline");
        assert!(card.stroke.color != backdrop, "the drop card contrasts with the {mode:?} surround");
        assert!(card.corner_radius.nw < 12, "the drop card uses control corners");
    }
}

/// A one-point change at the breakpoint switches from a centred page to the reading-start rail.
#[trial]
fn the_home_screen_changes_layout_at_640_points_in_both_directions() {
    for rtl in [false, true] {
        let direction = if rtl { craft_i18n::Direction::Rtl } else { craft_i18n::Direction::Ltr };
        let (mut fixture, _) = home_screen(true);
        fixture.direction(direction).room(egui::vec2(639.0, 700.0)).settle();
        let rect = |label| fixture.by_label(label).expect(label).rect;
        let actions = rect("New…").union(rect("Open…"));
        assert!((rect("New…").center().y - rect("Open…").center().y).abs() < 1.0);
        assert!(actions.width() <= 520.0 && (actions.center().x - 319.5).abs() < 1.0);
        assert!(rect("Home").top() > rect("Recent").top());

        fixture.room(egui::vec2(640.0, 700.0)).settle();
        let rect = |label| fixture.by_label(label).expect(label).rect;
        assert!(rect("New…").bottom() < rect("Open…").top());
        let (nav, content) = (rect("Home"), rect("Recent"));
        assert!(if rtl { nav.left() > content.right() } else { nav.right() < content.left() }, "RTL {rtl}: {nav:?} beside {content:?}");
    }
}

/// A short desktop rail scrolls as a unit without changing the page beside it.
#[trial]
fn a_short_home_rail_scrolls_to_its_community_links() {
    let (mut fixture, _) = home_screen(true);
    fixture.room(egui::vec2(1100.0, 120.0)).settle();
    let recent = fixture.by_label("Recent").expect("the page is visible").rect;
    let opening = fixture.by_label("New…").expect("the rail's first button");
    assert!(fixture.shown().contains(opening.center()));
    assert!(!fixture.by_label("GitHub").is_some_and(|link| fixture.shown().contains(link.center())));

    fixture.frame(vec![moved(opening.center())]).frame(vec![craft_ui::testing::pointer::wheel(-400.0)]).settle();
    let link = fixture.by_label("GitHub").expect("the end of the rail can be scrolled into view");
    assert!(fixture.shown().contains_rect(link.rect), "the link sits inside the short rail: {:?}", link.rect);
    assert_eq!(fixture.by_label("Recent").expect("the page stays visible").rect, recent);
}

/// The empty card has its own pointer and keyboard activation and the blank page opens only on a double-click.
#[trial]
fn the_home_drop_card_is_bounded_and_opens_by_keyboard_or_pointer() {
    use egui::{Key, Modifiers};

    let (mut fixture, log) = home_screen(false);
    fixture.room(egui::vec2(1100.0, 700.0)).settle();
    let card = fixture.by_label("Drop an image").expect("an empty page has a drop target");
    assert!((card.rect.width() - 540.0).abs() < 1.0 && (card.rect.height() - 200.0).abs() < 1.0, "{:?}", card.rect);
    assert!((card.center().y - fixture.shown().center().y).abs() < 24.0, "{:?}", card.rect);
    fixture.click(&card).settle();
    assert_eq!(*log.borrow(), vec![StartAction::Open]);

    log.borrow_mut().clear();
    let corner = fixture.shown().max - egui::vec2(30.0, 30.0);
    fixture.click_at(corner).click_at(corner).settle();
    assert_eq!(*log.borrow(), vec![StartAction::Open], "blank room opens once");

    let (mut fixture, log) = home_screen(false);
    fixture.room(egui::vec2(1100.0, 700.0)).settle();
    let card = fixture.by_label("Drop an image").expect("a separate keyboard target");
    let focused = |fixture: &Fixture| fixture.focused().and_then(|id| fixture.node_of(id)).is_some_and(|target| target.node == card.node);
    for _ in 0..10 {
        if focused(&fixture) {
            break;
        }
        fixture.key(Key::Tab, Modifiers::NONE).settle();
    }
    assert!(focused(&fixture), "Tab reaches the drop target");
    fixture.key(Key::Enter, Modifiers::NONE).settle();
    assert_eq!(*log.borrow(), vec![StartAction::Open]);
}

/// An empty recent list on a page says so in a line at the reading start under its heading, where its rows would
/// begin, not in the start screen's centred empty state (a File page's Open list).
#[trial]
fn an_empty_recent_list_says_so_at_the_reading_start() {
    let files: Vec<RecentFile> = Vec::new();
    let mut fixture = Fixture::new(move |ui| {
        let _ = RecentList::new(&files).empty("Nothing opened yet").show(ui);
    });
    fixture.room(egui::Vec2::new(700.0, 500.0));
    fixture.settle();
    let line = fixture.by_label("Nothing opened yet").expect("the empty line shows");
    assert!(line.rect.left() < 60.0, "the line starts at the list's start edge: {:?}", line.rect);
    assert!(line.rect.width() < 300.0, "the line is as wide as its text: {:?}", line.rect);
}

/// Header options replace the section's title and keep trailing controls separate from its rows.
#[trial]
fn a_recent_list_owns_one_heading_and_its_trailing_controls() {
    let files = Rc::new(RefCell::new(vec![RecentFile::new("/tmp/work/Poster.psd", "Poster.psd")]));
    let supplied = files.clone();
    let customized = Rc::new(RefCell::new(false));
    let custom = customized.clone();
    let default_title = Rc::new(RefCell::new(String::new()));
    let title = default_title.clone();
    let heading = "Presentations";
    let control = "Clear recent presentations";
    let mut fixture = Fixture::new(move |ui| {
        *title.borrow_mut() = Env::of(ui).words::<ShellWords>().recent.as_str().to_owned();
        let current = supplied.borrow().clone();
        let list = RecentList::new(&current);
        let list = if *custom.borrow() {
            list.heading(heading).controls(|ui, _| {
                if craft_ui::contract::clicked(&Button::new(control).show(ui)) {
                    supplied.borrow_mut().clear();
                }
            })
        } else {
            list
        };
        let _ = list.show(ui);
    });
    fixture.room(egui::vec2(700.0, 500.0)).settle();
    let default = default_title.borrow().clone();
    let headings = |fixture: &Fixture, title: &str| fixture.texts().iter().filter(|run| run.text == title).count();
    assert_eq!(headings(&fixture, &default), 1);
    assert!(fixture.by_label(control).is_none());
    let original_title = fixture.texts().iter().find(|run| run.text == default).unwrap().rect;
    let original_row = fixture.by_label("Poster.psd, /tmp/work").expect("the default recent row").rect;
    assert!(original_title.bottom() <= original_row.top());

    *customized.borrow_mut() = true;
    fixture.settle();
    assert_eq!(headings(&fixture, heading), 1);
    assert_eq!(headings(&fixture, &default), 0, "the supplied heading replaces the default");
    let title = fixture.texts().iter().find(|run| run.text == heading).unwrap().rect;
    let clear = fixture.by_label(control).expect("the header's own control");
    let row = fixture.by_label("Poster.psd, /tmp/work").expect("the recent row");
    assert!(clear.rect.left() >= title.right());
    assert!(clear.rect.top() < title.bottom() && title.top() < clear.rect.bottom());
    assert!(row.rect.top() >= clear.rect.bottom());
    fixture.click(&clear).idle(2);
    assert!(files.borrow().is_empty());
    assert!(fixture.by_label("Poster.psd, /tmp/work").is_none());
    assert_eq!(headings(&fixture, heading), 1);
}

/// The template cards of a greeting page, as `(width, height)` of the card named "Memo", for the knobs `shape` sets.
fn memo_card(shape: impl for<'a> Fn(StartScreen<'a>) -> StartScreen<'a> + 'static) -> egui::Vec2 {
    let templates = vec![Template::new("memo", "Memo", ""), Template::new("report", "Report", "")];
    let (mut view, mut sort) = (RecentView::List, RecentSort::Opened);
    let mut fixture = Fixture::new(move |ui| {
        let _ =
            shape(StartScreen::new(Bind::bound(&mut view), Bind::bound(&mut sort), &[]).layout(StartLayout::Greeting).templates(&templates)).show(ui);
    });
    fixture.room(egui::Vec2::new(1100.0, 700.0));
    fixture.settle();
    fixture.by_label("Memo").expect("the card shows").rect.size()
}

/// An app can give its card pictures a shape and a fixed width: by default the cards are 16:9 and grow to fill the row,
/// with `picture_aspect(3, 4)` and `card_zoom(1.0)` they are portrait and stay narrow.
#[trial]
fn a_start_screen_takes_the_shape_and_width_of_its_card_pictures() {
    let default = memo_card(|screen| screen);
    assert!(default.x > default.y * 1.3, "the default card is a wide 16:9 card: {default:?}");
    let page = memo_card(|screen| screen.picture_aspect(3, 4).card_zoom(1.0));
    assert!(page.y > page.x, "a 3:4 card is taller than wide: {page:?}");
    assert!(page.x < default.x * 0.7, "a card at zoom 1 does not grow to fill the row: {page:?}");
}

/// The Column page of `files` in a 1600 by 900 room: title, subtitle, New and Open, the recent rows, a page template
/// and the links, the first a call to action. Returns the fixture and the column's widest width.
fn column_page(files: Vec<RecentFile>) -> (Fixture, f32) {
    column_page_in(files, RootEnv::default())
}

/// `column_page` under the app's `root`.
fn column_page_in(files: Vec<RecentFile>, root: RootEnv) -> (Fixture, f32) {
    let column = Rc::new(RefCell::new(0.0));
    let widest = column.clone();
    let templates = vec![Template::new("letter", "Letter", "612 × 792 pt").page(612.0, 792.0)];
    let links = vec![
        StartLink::url("Join the community", Some(craft_behavior::IconId::new("globe")), "https://example.com/chat").primary(),
        StartLink::url("Website", Some(craft_behavior::IconId::new("globe")), "https://example.com"),
        StartLink::url("Source", None, "https://example.com/source"),
    ];
    let mut fixture = Fixture::new(move |ui| {
        *widest.borrow_mut() = Env::of(ui).tokens.size.page.column;
        let (mut view, mut sort) = (RecentView::Grid, RecentSort::Opened);
        let _ = StartScreen::new(Bind::bound(&mut view), Bind::bound(&mut sort), &files)
            .layout(StartLayout::Column)
            .title("Welcome")
            .subtitle("Make something")
            .templates(&templates)
            .links(&links)
            .links_title("Community")
            .drop_hint("Drop files here")
            .show(ui);
    });
    fixture.root(root).room(egui::Vec2::new(1600.0, 900.0)).settle();
    let column = *column.borrow();
    (fixture, column)
}

/// A Column page stands centred in a wide room, no wider than its column, with its parts in the page's order: the
/// title over the subtitle, New and Open, Recent, the templates, then the links.
#[trial]
fn a_column_page_stands_centred_with_its_parts_in_order() {
    let (fixture, column) = column_page(vec![RecentFile::new("/tmp/Report.vc", "Report.vc")]);
    let find = |label: &str| fixture.by_label(label).unwrap_or_else(|| panic!("{label} shows"));
    let order = ["Welcome", "Make something", "New…", "Report.vc, /tmp", "Letter, 612 × 792 pt", "Community", "Join the community", "Website"];
    let parts: Vec<_> = order.iter().map(|label| find(label)).collect();
    for (pair, labels) in parts.windows(2).zip(order.windows(2)) {
        assert!(pair[0].rect.top() < pair[1].rect.top(), "{} stands above {}: {:?} {:?}", labels[0], labels[1], pair[0].rect, pair[1].rect);
    }
    let middle = 800.0;
    for label in ["Welcome", "Make something", "Community", "Join the community", "Website"] {
        let centre = find(label).rect.center().x;
        assert!((centre - middle).abs() < 2.0, "{label} is centred: {centre}");
    }
    let (new, open) = (find("New…").rect, find("Open…").rect);
    assert!(((new.left() + open.right()) / 2.0 - middle).abs() < 2.0, "New and Open stand centred together: {new:?} {open:?}");
    let (row, card) = (find("Report.vc, /tmp").rect, find("Letter, 612 × 792 pt").rect);
    assert!(row.left() >= middle - column / 2.0 - 1.0 && row.right() <= middle + column / 2.0 + 1.0, "the rows keep to the column: {row:?}");
    assert!(card.left() >= row.left() - 1.0, "the cards start inside the column: {card:?} {row:?}");
}

/// The Column page shows Recent only when there are recent files: no section, no drop card and no view switch
/// without them.
#[trial]
fn a_column_page_shows_recent_only_with_files() {
    let (with, _) = column_page(vec![RecentFile::new("/tmp/Report.vc", "Report.vc")]);
    assert!(with.by_label("Recent").is_some(), "Recent shows with a file");
    assert!(with.by_label("Grid").is_none(), "the column has no view switch");
    let (without, _) = column_page(Vec::new());
    assert!(without.by_label("Recent").is_none(), "no Recent section without files");
    assert!(without.by_label("Drop files here").is_none(), "no drop card on a column page");
    assert!(without.by_label("Letter, 612 × 792 pt").is_some(), "the templates still show");
}

/// The call to action is a pill button taller than the plain links, and a click on it opens its URL; the other links
/// stay links.
#[trial]
fn a_column_call_to_action_is_a_pill_that_opens_its_url() {
    let (mut fixture, _) = column_page(Vec::new());
    let (pill, link) = (fixture.by_label("Join the community").expect("the pill"), fixture.by_label("Website").expect("the link"));
    assert!(fixture.by_role(Role::BUTTON).iter().any(|button| button.node == pill.node), "the call to action is a button");
    assert!(fixture.by_role(Role::LINK).iter().any(|plain| plain.node == link.node), "the other links are links");
    assert!(pill.rect.height() > link.rect.height(), "the pill stands taller than a link: {:?} {:?}", pill.rect, link.rect);
    fixture.click(&pill).idle(2);
    let opens = fixture.opened().iter().any(|request| matches!(request, OpenRequest::Url { url, .. } if url == "https://example.com/chat"));
    assert!(opens, "the pill opens its URL: {:?}", fixture.opened());
}

/// The fill under `link` in the painted frame of a start page in `layout` and a `room`, under `root`: the last filled
/// rectangle that holds the link. Returns that fill, the panel's colour, and `accent.text` with the text minimum.
fn ground_under_link(root: RootEnv, layout: StartLayout, room: egui::Vec2, link: &str) -> (egui::Color32, egui::Color32, f64, f64) {
    use craft_ui::testing::Frames;
    use egui::Color32;

    let color = |c: craft_theme::Rgba| Color32::from(craft_theme::Srgba::from(c));
    let links = vec![
        StartLink::url("Join the community", None, "https://example.com/chat").primary(),
        StartLink::url("Website", None, "https://example.com"),
        StartLink::url("Docs", None, "https://example.test/docs"),
    ];
    let files = vec![RecentFile::new("/tmp/work/Poster.psd", "Poster.psd")];
    let contrast = craft_theme::text_contrast_min(root.appearance(&egui::Context::default()).contrast);
    let mut frames = Frames::new();
    frames.root(root);
    frames.screen(room);
    let (mut view, mut sort) = (RecentView::Grid, RecentSort::Opened);
    let (mut panel, mut ratio) = (Color32::TRANSPARENT, 0.0);
    let mut show = |ui: &mut egui::Ui| {
        let c = &Env::of(ui).tokens.color;
        panel = color(c.surface.panel);
        ratio = craft_theme::contrast_ratio(c.accent.text, c.surface.panel);
        let _ = StartScreen::new(Bind::bound(&mut view), Bind::bound(&mut sort), &files)
            .layout(layout)
            .links(&links)
            .more_templates("More templates")
            .show(ui);
    };
    frames.frame(Vec::new(), &mut show);
    frames.record_paint();
    frames.frame(Vec::new(), &mut show);
    let tree = frames.tree();
    let bounds = tree.keys().into_iter().find(|key| tree.name_of(*key) == Some(link)).and_then(|key| tree.bounds_of(key)).expect("the link");
    let paint = frames.take_paint().expect("the frame drew the page");
    let mut fills = Vec::new();
    for shape in &paint.shapes {
        filled_rects(&shape.shape, &mut fills);
    }
    let ground = fills.into_iter().rev().find_map(|(rect, fill)| rect.contains_rect(bounds).then_some(fill)).expect("a fill under the link");
    (ground, panel, ratio, contrast)
}

/// The filled rectangles of `shape` in paint order, those inside a `Shape::Vec` included.
fn filled_rects(shape: &egui::Shape, out: &mut Vec<(egui::Rect, egui::Color32)>) {
    match shape {
        egui::Shape::Rect(rect) if rect.fill.a() != 0 => out.push((rect.rect, rect.fill)),
        egui::Shape::Vec(shapes) => shapes.iter().for_each(|shape| filled_rects(shape, out)),
        _ => {}
    }
}

/// The links a start page draws as `Link`s stand on the panel surface, where the theme holds link text to the text
/// minimum, in every built-in theme, mode and contrast: on a Column page, in the rail, after the sections, and the
/// Greeting page's more-templates link.
#[trial]
fn start_page_links_stand_on_the_panel_surface() {
    use craft_theme::{Contrast, Mode, Variants};

    let pages = [
        (StartLayout::Column, egui::vec2(1600.0, 900.0), "Website"),
        (StartLayout::Gallery, egui::vec2(1600.0, 900.0), "Website"),
        (StartLayout::Gallery, egui::vec2(420.0, 1600.0), "Website"),
        (StartLayout::Greeting, egui::vec2(1600.0, 900.0), "More templates"),
    ];
    let mut failures = Vec::new();
    for theme in craft_theme::builtins() {
        let modes: &[Mode] = match theme.variants {
            Variants::Both => &[Mode::Light, Mode::Dark],
            Variants::LightOnly => &[Mode::Light],
            Variants::DarkOnly => &[Mode::Dark],
        };
        for &mode in modes {
            for contrast in [Contrast::Standard, Contrast::High] {
                for (layout, room, link) in pages {
                    let root = RootEnv::default().theme(theme.id.clone()).mode(mode).contrast(contrast);
                    let (ground, panel, ratio, min) = ground_under_link(root, layout, room, link);
                    let case = format!("{} {mode:?} {contrast:?} {layout:?} {room:?} {link}", theme.id.as_str());
                    if ground != panel {
                        failures.push(format!("{case}: the link stands on {ground:?}, not the panel {panel:?}"));
                    }
                    if ratio < min {
                        failures.push(format!("{case}: accent.text on the panel is {ratio:.2}:1"));
                    }
                }
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// A Column page takes its room above the column and its call to action's height from the page sizes, which an app
/// sets (VectorCraft's 60-point margin and 36-point pill).
#[trial]
fn a_column_page_follows_its_page_sizes() {
    let shown = |margin: f32, action: f32| {
        let mut sizes = AppSizes::default();
        sizes.all.insert("size.page.margin".to_owned(), SizeValue::Number(margin));
        sizes.all.insert("size.page.action".to_owned(), SizeValue::Number(action));
        let mut root = RootEnv::default();
        root.sizes = Arc::new(sizes);
        let (fixture, _) = column_page_in(Vec::new(), root);
        let (title, pill) = (fixture.by_label("Welcome").expect("the title"), fixture.by_label("Join the community").expect("the pill"));
        assert!(title.rect.top() >= margin, "the title stands the margin {margin} below the page's top: {:?}", title.rect);
        assert!(pill.rect.height() >= action - 0.5, "the pill is {action} high: {:?}", pill.rect);
        (title.rect.top(), pill.rect.height())
    };
    let (low, high) = (shown(20.0, 24.0), shown(90.0, 48.0));
    assert!(high.0 > low.0 && high.1 > low.1, "a larger margin lowers the column and a larger action height raises the pill: {low:?} {high:?}");
}

/// A Column page whose column fits its view does not scroll, even when the margin under the column does not fit: a
/// wheel leaves the page where it is. A column taller than its view scrolls to its end with the whole margin under its
/// last link.
#[trial]
fn a_column_page_scrolls_only_when_its_column_overflows() {
    let margin = 60.0;
    let mut sizes = AppSizes::default();
    sizes.all.insert("size.page.margin".to_owned(), SizeValue::Number(margin));
    let mut root = RootEnv::default();
    root.sizes = Arc::new(sizes);
    let (mut fixture, _) = column_page_in(Vec::new(), root);
    fixture.room(egui::vec2(1600.0, 3000.0)).settle();
    let end = fixture.by_label("Source").expect("the last link").rect.bottom();
    // The title's move under a wheel to the end in a room `height` high, and the last link's rect after it.
    let wheeled = |fixture: &mut Fixture, height: f32| {
        fixture.room(egui::vec2(1600.0, height)).settle();
        let title = fixture.by_label("Welcome").expect("the title").rect;
        fixture.frame(vec![moved(title.center())]).frame(vec![craft_ui::testing::pointer::wheel(-2000.0)]).settle();
        let after = fixture.by_label("Welcome").expect("the title stays known").rect;
        (after.top() - title.top(), fixture.by_label("Source").expect("the last link").rect)
    };
    let (moved_by, _) = wheeled(&mut fixture, end + margin / 2.0);
    assert!(moved_by.abs() < 0.5, "a column that fits does not scroll for the margin under it: moved {moved_by}");
    // A column that ends less than an item gap above the view's bottom still fits. The column's own bottom edge stands a
    // little under its last link, so the view ends 8 points under the link.
    let (moved_by, _) = wheeled(&mut fixture, end + 8.0);
    assert!(moved_by.abs() < 0.5, "a column that ends just above the view's bottom does not scroll: moved {moved_by}");
    let height = end - margin;
    let (moved_by, source) = wheeled(&mut fixture, height);
    assert!(moved_by < -1.0, "a column taller than the view scrolls: moved {moved_by}");
    assert!(height - source.bottom() >= margin - 0.5, "the whole margin stands under the last link at the end: {source:?} in {height}");
}

/// A Column page takes its rhythm from the page sizes, which an app sets (VectorCraft's roomier Home): the subtitle
/// under the title, New and Open under them and beside each other, the sections, a heading over its body and the links
/// each stand further apart, and New and Open stand taller and wider.
#[trial]
fn a_column_page_takes_its_rhythm_from_the_page_sizes() {
    let shown = |roomy: bool| {
        let mut sizes = AppSizes::default();
        let page = [
            ("size.page.gap.title", 16.0),
            ("size.page.gap.lead", 40.0),
            ("size.page.gap.actions", 30.0),
            ("size.page.gap.section", 48.0),
            ("size.page.gap.heading", 24.0),
            ("size.page.gap.link", 20.0),
            ("size.page.link", 36.0),
            ("size.page.button", 40.0),
            ("size.page.button_side", 30.0),
        ];
        for (path, value) in page.into_iter().filter(|_| roomy) {
            sizes.all.insert(path.to_owned(), SizeValue::Number(value));
        }
        let mut root = RootEnv::default();
        root.sizes = Arc::new(sizes);
        let (fixture, _) = column_page_in(vec![RecentFile::new("/tmp/Report.vc", "Report.vc")], root);
        let rect = |label: &str| fixture.by_label(label).unwrap_or_else(|| panic!("{label} shows")).rect;
        let (title, subtitle, new, open) = (rect("Welcome"), rect("Make something"), rect("New…"), rect("Open…"));
        let (recent, community, pill, website, source) =
            (rect("Recent"), rect("Community"), rect("Join the community"), rect("Website"), rect("Source"));
        [
            ("title to subtitle", subtitle.top() - title.bottom()),
            ("subtitle to New", new.top() - subtitle.bottom()),
            ("New to Open", open.left() - new.right()),
            ("New's height", new.height()),
            ("New's width", new.width()),
            ("New to Recent", recent.top() - new.bottom()),
            ("Community to the pill", pill.top() - community.bottom()),
            ("pill to link", website.top() - pill.bottom()),
            ("link to link", source.top() - website.bottom()),
        ]
    };
    for ((what, standard), (_, roomy)) in shown(false).into_iter().zip(shown(true)) {
        assert!(roomy > standard + 1.0, "{what} grows with the page sizes: {standard} → {roomy}");
    }
}

/// With `RecentRows::Inline` a recent file's folder follows its name on the name's line; with the default two lines,
/// it takes a line of its own under the name.
#[trial]
fn an_inline_recent_row_sets_the_folder_on_the_names_line() {
    let rows = |inline: bool| {
        let mut fixture = Fixture::new(move |ui| {
            let files = [RecentFile::new("/srv/projects/Projects/Travel.fcproj", "Travel.fcproj")];
            let list = RecentList::new(&files);
            let _ = if inline { list.rows(RecentRows::Inline) } else { list }.show(ui);
        });
        fixture.room(egui::Vec2::new(800.0, 400.0)).settle();
        let texts = fixture.texts();
        let name = texts.iter().find(|painted| painted.text.starts_with("Travel.fcproj")).map(|painted| painted.rect).expect("the name");
        let folder = texts.iter().find(|painted| painted.text.contains("/srv/projects/Projects")).map(|painted| painted.rect).expect("the folder");
        (name, folder)
    };
    let (name, folder) = rows(true);
    assert!((folder.center().y - name.center().y).abs() < name.height() / 2.0, "inline, the folder is on the name's line: {folder:?}, {name:?}");
    assert!(folder.left() > name.right(), "inline, the folder follows the name: {name:?} {folder:?}");
    assert!(folder.height() < name.height(), "inline, the folder is set smaller than the name: {folder:?}, {name:?}");
    let (name, folder) = rows(false);
    assert!(folder.top() >= name.bottom() - 0.5, "stacked, the folder is under the name: {folder:?}, {name:?}");
}

/// Where the title of a greeting page lands under the app's greeting inset `inset` (`None`: the default).
fn greeting_title(inset: Option<craft_ui::shell::GreetingInset>) -> egui::Rect {
    let mut fixture = Fixture::new(move |ui| {
        let (mut view, mut sort) = (RecentView::List, RecentSort::Opened);
        craft_ui::runtime::env::with_env(
            ui,
            |overrides| {
                if let Some(inset) = inset {
                    overrides.values.set(inset);
                }
            },
            |ui| {
                let _ = StartScreen::new(Bind::bound(&mut view), Bind::bound(&mut sort), &[]).layout(StartLayout::Greeting).title("Import").show(ui);
            },
        );
    });
    fixture.room(egui::Vec2::new(800.0, 600.0)).settle();
    fixture.texts().iter().find(|painted| painted.text == "Import").map(|painted| painted.rect).expect("the page title")
}

/// By default a greeting page stands the regular padding from the room's edges; `GreetingInset::Roomy` stands it
/// further in, and `GreetingInset::PageMargin` (FilmCraft's) further still.
#[trial]
fn a_greeting_page_at_the_page_margin_stands_further_in() {
    use craft_ui::shell::GreetingInset;
    let (default, regular) = (greeting_title(None), greeting_title(Some(GreetingInset::Regular)));
    let (roomy, margin) = (greeting_title(Some(GreetingInset::Roomy)), greeting_title(Some(GreetingInset::PageMargin)));
    assert!((default.left() - regular.left()).abs() < 0.5, "the default is the regular padding: {default:?} against {regular:?}");
    assert!(roomy.left() > regular.left() && roomy.top() > regular.top(), "roomy moves the title in: {roomy:?} against {regular:?}");
    assert!(margin.left() > roomy.left() && margin.top() > roomy.top(), "the page margin moves the title in: {margin:?} against {roomy:?}");
}
