//! The library panel: what each state shows, reports and announces, the keyboard, and the small pictures it keeps.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use craft_artcraft_ui::{
    Account, AccountAction, AccountNotices, Balance, LibraryAction, LibraryFolder, LibraryFolderId, LibraryFolders, LibraryPanel, LibraryPicture,
    LibraryPictureId, LibraryPlacing, LibraryShown, LibraryStage, LibraryState, LibraryTrouble, LibraryView, PlaceProblem, SignedIn, SignedOut,
    SmallPicture,
};
use craft_i18n::{CalendarDate, DateTime};
use craft_ui::runtime::env::{Direction, Scale};
use craft_ui::testing::focus::AccessActionKind;
use craft_ui::testing::relations::{above, inside};
use craft_ui::testing::{Fixture, pointer, trial};
use egui::{ColorImage, Event, Key, Modifiers, Rect, TextureOptions, Vec2, vec2};

use crate::support::{
    APP, click, find, focused, has, inject_click, key, lines_read_left_to_right, mira, name, names, press_by_keyboard, press_by_screen_reader, said,
};

const GRID: &str = "@mira's pictures";
const LINK: &str = "Open Library on Website";

fn id(at: usize) -> LibraryPictureId {
    LibraryPictureId::new(&at.to_string())
}

/// `count` pictures named "Lake 0" and so on.
fn lakes(count: usize) -> Vec<LibraryPicture> {
    (0..count).map(|at| LibraryPicture::new(id(at)).title(&format!("Lake {at}"))).collect()
}

fn folder(key: &str, name: &str, depth: usize) -> LibraryFolder {
    LibraryFolder::new(LibraryFolderId::new(key), name, depth)
}

fn sketches() -> LibraryShown {
    LibraryShown::Folder(LibraryFolderId::new("s"))
}

/// The view with what `change` makes of it, over five pictures, all read, and an open document.
fn view(change: impl FnOnce(&mut LibraryView)) -> LibraryView {
    let mut view = LibraryView::new();
    view.folders = LibraryFolders::Ready(vec![folder("c", "Clients", 0), folder("s", "Sketches", 1)]);
    view.pictures = lakes(5);
    view.stage = LibraryStage::Complete;
    view.document_open = true;
    change(&mut view);
    view
}

/// The panel over an account and a view the trial changes.
struct Rig {
    fixture: Fixture,
    account: Rc<RefCell<Account>>,
    view: Rc<RefCell<LibraryView>>,
    state: Rc<RefCell<LibraryState>>,
    room: Rc<Cell<Vec2>>,
    actions: Rc<RefCell<Vec<LibraryAction>>>,
}

impl Rig {
    fn new(view: LibraryView) -> Self {
        Rig::of(Account::SignedIn(mira(Balance::Known(512))), view)
    }

    fn of(account: Account, view: LibraryView) -> Self {
        let (account, view) = (Rc::new(RefCell::new(account)), Rc::new(RefCell::new(view)));
        let (state, actions) = (Rc::new(RefCell::new(LibraryState::new())), Rc::new(RefCell::new(Vec::new())));
        let room = Rc::new(Cell::new(vec2(300.0, 600.0)));
        let (whose, given, kept, seen, size) = (account.clone(), view.clone(), state.clone(), actions.clone(), room.clone());
        let mut notices = AccountNotices::new();
        let mut fixture = Fixture::new(move |ui| {
            let region = Rect::from_min_size(ui.min_rect().min, size.get());
            craft_ui::testing::layout::in_region(ui, region, |ui| {
                let action = LibraryPanel::new(APP, &whose.borrow(), &given.borrow(), &mut kept.borrow_mut(), &mut notices).show(ui);
                seen.borrow_mut().extend(action);
            });
        });
        fixture.room(vec2(800.0, 700.0)).settle();
        Rig { fixture, account, view, state, room, actions }
    }

    fn change(&mut self, change: impl FnOnce(&mut LibraryView)) {
        change(&mut self.view.borrow_mut());
        self.fixture.idle(4).settle();
    }

    fn sign(&mut self, account: Account) {
        *self.account.borrow_mut() = account;
        self.fixture.idle(4).settle();
    }

    fn disabled(&self, label: &str) -> bool {
        self.fixture.tree().is_disabled_key(find(&self.fixture, label).node)
    }

    fn double_click(&mut self, label: &str) {
        let target = find(&self.fixture, label);
        self.fixture.click(&target);
        self.fixture.click(&target).settle();
    }

    /// What was asked for since the last call.
    fn asked(&self) -> Vec<LibraryAction> {
        std::mem::take(&mut self.actions.borrow_mut())
    }

    fn wanted(&self) -> Vec<LibraryPictureId> {
        self.state.borrow_mut().take_wanted()
    }

    /// Answers what the panel wants with `picture`, until it wants nothing more.
    fn give(&mut self, picture: &SmallPicture) {
        loop {
            let wanted = self.wanted();
            if wanted.is_empty() {
                return;
            }
            for id in wanted {
                self.state.borrow_mut().give(id, picture.clone());
            }
            self.fixture.idle(1).settle();
        }
    }

    fn small(&self) -> SmallPicture {
        SmallPicture::Ready(self.fixture.ctx().load_texture("small", ColorImage::example(), TextureOptions::LINEAR))
    }
}

#[trial]
fn each_control_reports_what_it_asks_for() {
    let mut rig = Rig::new(view(|view| view.stage = LibraryStage::More));
    click(&mut rig.fixture, "Refresh");
    assert_eq!(rig.asked(), [LibraryAction::Refresh]);
    click(&mut rig.fixture, "Load More");
    assert_eq!(rig.asked(), [LibraryAction::LoadMore]);
    assert!(!has(&rig.fixture, "Place"), "there is nothing to place yet");
    click(&mut rig.fixture, "Lake 1");
    assert_eq!(rig.asked(), [], "a selected picture is no request");
    assert_eq!(rig.state.borrow().selected(), Some(&id(1)));
    click(&mut rig.fixture, "Place");
    assert_eq!(rig.asked(), [LibraryAction::Place(id(1))]);
    click(&mut rig.fixture, LINK);
    assert_eq!(rig.asked(), [LibraryAction::OpenLibrary]);
}

#[trial]
fn on_a_right_to_left_screen_the_heading_keeps_the_sign_in_front_of_the_name() {
    let mut rig = Rig::new(view(|_| ()));
    rig.fixture.direction(Direction::Rtl).settle();
    lines_read_left_to_right(&mut rig.fixture, &[GRID]);
}

#[trial]
fn a_folder_is_picked_in_the_show_menu() {
    let mut rig = Rig::new(view(|_| ()));
    click(&mut rig.fixture, "Show");
    assert!(above(find(&rig.fixture, "Clients").rect, find(&rig.fixture, "Sketches").rect));
    click(&mut rig.fixture, "Sketches");
    assert_eq!(rig.asked(), [LibraryAction::Show(sketches())]);
    click(&mut rig.fixture, "Show");
    click(&mut rig.fixture, "Not in a Folder");
    assert_eq!(rig.asked(), [LibraryAction::Show(LibraryShown::NotInFolder)]);
}

/// Each list is a reading, so only a picked one is asked for.
#[trial]
fn passing_the_entries_of_the_show_menu_asks_for_nothing() {
    let mut rig = Rig::new(view(|_| ()));
    press_by_keyboard(&mut rig.fixture, "Show");
    key(&mut rig.fixture, Key::ArrowDown);
    key(&mut rig.fixture, Key::ArrowDown);
    assert!(has(&rig.fixture, "Sketches"), "the list is open");
    assert_eq!(rig.asked(), []);
    key(&mut rig.fixture, Key::Escape);
    assert_eq!(rig.asked(), []);
    press_by_keyboard(&mut rig.fixture, "Show");
    key(&mut rig.fixture, Key::End);
    key(&mut rig.fixture, Key::Enter);
    assert_eq!(rig.asked(), [LibraryAction::Show(sketches())]);

    let mut rig = Rig::new(view(|view| view.shown = LibraryShown::NotInFolder));
    let show = find(&rig.fixture, "Show");
    rig.fixture.access(AccessActionKind::Focus, &show).settle();
    key(&mut rig.fixture, Key::ArrowDown);
    assert_eq!((rig.asked(), focused(&rig.fixture)), (vec![], "Show".to_owned()), "the closed menu does not go through the folders");

    let show = find(&rig.fixture, "Show").rect.center();
    rig.fixture.frame(vec![Event::PointerMoved(show)]);
    rig.fixture.frame(vec![pointer::wheel_lines(-1.0)]);
    rig.fixture.idle(4).settle();
    assert_eq!(rig.asked(), [], "the wheel over the menu picks no list");
}

#[trial]
fn a_folder_without_a_name_that_can_be_shown_is_called_folder() {
    let mut rig = Rig::new(view(|view| view.folders = LibraryFolders::Ready(vec![folder("s", " \u{200B}", 0)])));
    click(&mut rig.fixture, "Show");
    click(&mut rig.fixture, "Folder");
    assert_eq!(rig.asked(), [LibraryAction::Show(sketches())]);
}

#[trial]
fn each_level_of_nested_folders_stands_in_by_the_same_step() {
    for (panel, window) in [(260.0, 280.0), (800.0, 820.0)] {
        let nested = vec![folder("c", "Clients", 0), folder("n", "Northern Lakes", 1), folder("s", "Sketches", 2)];
        let mut rig = Rig::new(view(|view| view.folders = LibraryFolders::Ready(nested)));
        rig.room.set(vec2(panel, 600.0));
        rig.fixture.window(vec2(window, 700.0)).settle();
        click(&mut rig.fixture, "Show");
        let start = |text: &str| rig.fixture.texts().iter().find(|painted| painted.text == text).expect("the folder").rect.left();
        let steps = [start("Northern Lakes") - start("Clients"), start("Sketches") - start("Northern Lakes")];
        assert!(steps[0] > 0.0 && (steps[0] - steps[1]).abs() < 0.5, "uneven steps in a panel {panel} wide: {steps:?}");
    }
}

#[trial]
fn folders_that_could_not_be_read_can_be_tried_again_from_the_menu() {
    let mut rig = Rig::new(view(|view| view.folders = LibraryFolders::Failed));
    click(&mut rig.fixture, "Show");
    assert!(names(&rig.fixture).contains("Folders could not be loaded."));
    assert!(has(&rig.fixture, "Not in a Folder"), "the lists that need no folder names still work");
    click(&mut rig.fixture, "Try Again");
    assert_eq!(rig.asked(), [LibraryAction::RetryFolders]);
}

#[trial]
fn the_menu_says_that_folders_load_and_offers_the_other_lists() {
    let mut rig = Rig::new(view(|view| view.folders = LibraryFolders::Loading));
    click(&mut rig.fixture, "Show");
    assert!(names(&rig.fixture).contains("Loading folders..."));
    click(&mut rig.fixture, "Not in a Folder");
    assert_eq!(rig.asked(), [LibraryAction::Show(LibraryShown::NotInFolder)]);
}

#[trial]
fn injected_input_reports_nothing_and_a_screen_reader_does() {
    let mut rig = Rig::new(view(|view| view.stage = LibraryStage::More));
    click(&mut rig.fixture, "Lake 1");
    for label in ["Refresh", "Load More", "Place", LINK] {
        inject_click(&mut rig.fixture, label);
        assert_eq!(rig.asked(), [], "{label}");
    }
    press_by_screen_reader(&mut rig.fixture, "Place");
    assert_eq!(rig.asked(), [LibraryAction::Place(id(1))]);

    let mut rig = Rig::of(Account::SignedOut(SignedOut::ByChoice), LibraryView::new());
    inject_click(&mut rig.fixture, "Sign In with Browser");
    assert_eq!(rig.asked(), []);
}

#[trial]
fn enter_and_a_double_click_place_a_picture() {
    let mut rig = Rig::new(view(|_| ()));
    let grid = find(&rig.fixture, GRID);
    rig.fixture.access(AccessActionKind::Focus, &grid).settle();
    key(&mut rig.fixture, Key::ArrowRight);
    key(&mut rig.fixture, Key::ArrowRight);
    let selected = rig.state.borrow().selected().cloned().expect("the arrow keys select");
    assert_eq!(rig.asked(), []);
    key(&mut rig.fixture, Key::Enter);
    assert_eq!(rig.asked(), [LibraryAction::Place(selected)]);

    rig.double_click("Lake 3");
    assert_eq!(rig.asked(), [LibraryAction::Place(id(3))]);
}

#[trial]
fn the_tab_key_goes_through_the_panel_in_order() {
    let mut rig = Rig::new(view(|view| view.stage = LibraryStage::More));
    click(&mut rig.fixture, "Lake 1");
    press_by_keyboard(&mut rig.fixture, "Refresh");
    let mut order = Vec::new();
    for _ in 0..5 {
        key(&mut rig.fixture, Key::Tab);
        order.push(focused(&rig.fixture));
    }
    let tile = order.remove(1);
    assert!(tile == GRID || tile == "Lake 1", "the tiles are one stop: {tile}");
    assert_eq!(order, ["Show", "Load More", "Place", LINK]);
}

/// The reasons a picture cannot be placed: Place says why, and Enter announces it and asks for nothing.
#[trial]
fn a_picture_that_cannot_be_placed_says_why() {
    let too_large = "This picture is too large to place from here. Download it from the website and use File > Place.";
    type Change = fn(&mut LibraryView);
    let cases: [(Change, &str); 5] = [
        (|view| view.placing = LibraryPlacing::Problem(id(1), PlaceProblem::TooLarge), too_large),
        (|view| view.placing = LibraryPlacing::Problem(id(1), PlaceProblem::Unreadable), "This picture could not be read."),
        (|view| view.document_open = false, "Open a document first."),
        (|view| view.offline = true, "You are offline. Placing a picture needs a connection."),
        (|view| view.placing = LibraryPlacing::Problem(id(1), PlaceProblem::Gone), "This picture is no longer available."),
    ];
    for (change, why) in cases {
        let mut rig = Rig::new(view(change));
        click(&mut rig.fixture, "Lake 1");
        assert!(rig.disabled("Place"), "{why}");
        said(&rig.fixture);
        key(&mut rig.fixture, Key::Enter);
        assert_eq!((rig.asked(), said(&rig.fixture)), (vec![], vec![why.to_owned()]));
    }
}

#[trial]
fn one_picture_is_downloaded_at_a_time_and_can_be_canceled() {
    let mut rig = Rig::new(view(|_| ()));
    click(&mut rig.fixture, "Lake 1");
    let before = find(&rig.fixture, GRID).rect;
    rig.change(|view| view.placing = LibraryPlacing::Downloading(id(1)));
    assert!(has(&rig.fixture, "Downloading...") && !has(&rig.fixture, "Place"));
    assert_eq!(find(&rig.fixture, GRID).rect, before, "the tiles keep their place");
    said(&rig.fixture);
    rig.double_click("Lake 2");
    assert_eq!((rig.asked(), said(&rig.fixture)), (vec![], vec!["Downloading...".to_owned()]));
    let title = rig.fixture.texts().iter().any(|painted| painted.text == "Lake 1");
    assert!(title, "the footer names the picture that is downloading");
    click(&mut rig.fixture, "Cancel");
    assert_eq!(rig.asked(), [LibraryAction::CancelPlacing]);
}

#[trial]
fn a_placed_picture_is_announced_once_and_said_until_the_selection_changes() {
    let mut rig = Rig::new(view(|_| ()));
    click(&mut rig.fixture, "Lake 1");
    said(&rig.fixture);
    rig.change(|view| view.placing = LibraryPlacing::Placed(id(1)));
    assert_eq!(said(&rig.fixture), ["Picture placed."]);
    assert!(has(&rig.fixture, "Picture placed."));
    assert!(!rig.disabled("Place") && has(&rig.fixture, LINK), "the picture can be placed again");
    rig.fixture.idle(5).settle();
    assert_eq!(said(&rig.fixture), Vec::<String>::new());
    click(&mut rig.fixture, "Lake 2");
    assert!(!has(&rig.fixture, "Picture placed.") && has(&rig.fixture, "Place"));
    click(&mut rig.fixture, "Lake 1");
    assert!(!has(&rig.fixture, "Picture placed."), "the message does not come back");
    // The app still holds the first result when the same picture is placed again.
    click(&mut rig.fixture, "Place");
    rig.change(|view| view.placing = LibraryPlacing::Placed(id(1)));
    assert_eq!(said(&rig.fixture), ["Picture placed."]);
}

#[trial]
fn a_failed_download_is_tried_again_and_a_final_problem_is_not() {
    let mut rig = Rig::new(view(|_| ()));
    click(&mut rig.fixture, "Lake 1");
    said(&rig.fixture);
    rig.change(|view| view.placing = LibraryPlacing::Problem(id(1), PlaceProblem::NotDownloaded));
    assert_eq!(said(&rig.fixture), ["The picture could not be downloaded."]);
    click(&mut rig.fixture, "Try Again");
    assert_eq!(rig.asked(), [LibraryAction::Place(id(1))]);
    rig.change(|view| view.placing = LibraryPlacing::Downloading(id(1)));
    said(&rig.fixture);
    rig.change(|view| view.placing = LibraryPlacing::Problem(id(1), PlaceProblem::DocumentChanged));
    assert_eq!(said(&rig.fixture), ["The document changed before the picture arrived. Press Place again."]);
    assert!(!rig.disabled("Place"));
}

/// The person selected another picture, or listed others, before the download failed.
#[trial]
fn a_problem_with_a_picture_that_is_not_selected_names_it() {
    let failed = |view: &mut LibraryView| view.placing = LibraryPlacing::Problem(id(1), PlaceProblem::NotDownloaded);
    let shown = |rig: &Rig| rig.fixture.texts().iter().any(|painted| painted.text == "The picture could not be downloaded.");
    let mut rig = Rig::new(view(|view| view.placing = LibraryPlacing::Downloading(id(1))));
    click(&mut rig.fixture, "Lake 2");
    said(&rig.fixture);
    rig.change(failed);
    assert_eq!(said(&rig.fixture), ["Lake 1\nThe picture could not be downloaded."]);
    assert!(shown(&rig) && rig.fixture.texts().iter().any(|painted| painted.text == "Lake 1"));
    click(&mut rig.fixture, "Place");
    assert_eq!(rig.asked(), [LibraryAction::Place(id(2))], "the button is about the selected picture");
    click(&mut rig.fixture, "Lake 3");
    assert!(!shown(&rig));

    let long = "A paper boat on a very long river between two very high mountains in the last light of the day";
    let mut rig = Rig::new(view(|view| view.pictures[1] = LibraryPicture::new(id(1)).title(long)));
    said(&rig.fixture);
    rig.change(failed);
    let spoken = said(&rig.fixture).concat();
    let name = spoken.lines().next().expect("the picture's name").strip_suffix('…').expect("a long name is cut");
    assert!(long.starts_with(name));
    assert!(rig.fixture.texts().iter().any(|painted| painted.text.strip_suffix('…') == Some(name)));

    let mut rig = Rig::new(view(|view| view.placing = LibraryPlacing::Downloading(id(1))));
    rig.change(|view| view.pictures.clear());
    rig.change(failed);
    assert!(shown(&rig) && !has(&rig.fixture, "Place"), "there is no picture to place");
    click(&mut rig.fixture, "Show");
    click(&mut rig.fixture, "Sketches");
    rig.fixture.idle(2).settle();
    assert!(!shown(&rig), "it goes with the next list");

    let mut rig = Rig::new(view(failed));
    assert!(shown(&rig));
    click(&mut rig.fixture, "Lake 1");
    assert!(shown(&rig) && has(&rig.fixture, "Try Again"), "it stays when its own picture is selected");
    click(&mut rig.fixture, "Refresh");
    rig.fixture.idle(2).settle();
    assert!(!shown(&rig), "Refresh closes it");
}

/// The app still holds the problem after a refresh that found the picture.
#[trial]
fn a_picture_with_a_final_problem_can_be_placed_after_a_refresh() {
    let mut rig = Rig::new(view(|view| view.placing = LibraryPlacing::Problem(id(1), PlaceProblem::Gone)));
    click(&mut rig.fixture, "Lake 1");
    assert!(rig.disabled("Place"));
    click(&mut rig.fixture, "Refresh");
    rig.asked();
    assert!(!rig.disabled("Place"));
    rig.double_click("Lake 1");
    assert_eq!(rig.asked(), [LibraryAction::Place(id(1))]);
}

/// The person listed other pictures while one downloads.
#[trial]
fn a_list_that_loads_says_so_beside_a_download() {
    let mut rig = Rig::new(view(|view| view.placing = LibraryPlacing::Downloading(id(1))));
    rig.change(|view| (view.pictures, view.stage) = (Vec::new(), LibraryStage::Loading));
    assert!(has(&rig.fixture, "Loading your pictures...") && has(&rig.fixture, "Downloading..."));
    click(&mut rig.fixture, "Cancel");
    assert_eq!(rig.asked(), [LibraryAction::CancelPlacing]);
}

#[trial]
fn the_first_page_is_announced_when_it_arrives_and_when_it_fails() {
    let mut rig = Rig::new(LibraryView::new());
    assert!(has(&rig.fixture, "Loading your pictures...") && has(&rig.fixture, "Show"));
    assert_eq!(said(&rig.fixture), Vec::<String>::new());
    rig.change(|view| view.stage = LibraryStage::Failed(LibraryTrouble::Failed));
    assert_eq!(said(&rig.fixture), ["Your pictures could not be loaded."]);
    click(&mut rig.fixture, "Try Again");
    assert_eq!(rig.asked(), [LibraryAction::Refresh]);
    rig.change(|view| view.stage = LibraryStage::Loading);
    said(&rig.fixture);
    rig.change(|view| view.stage = LibraryStage::Failed(LibraryTrouble::Busy));
    assert_eq!(said(&rig.fixture), ["ArtCraft is busy. Wait a minute, then try again."]);
    rig.change(|view| view.stage = LibraryStage::Loading);
    rig.change(|new| *new = view(|view| view.pictures.truncate(1)));
    assert_eq!(said(&rig.fixture), ["1 picture loaded"]);
}

#[trial]
fn more_pictures_are_announced_by_how_many_came() {
    let mut rig = Rig::new(view(|view| view.stage = LibraryStage::More));
    rig.change(|view| view.stage = LibraryStage::LoadingMore);
    let more = find(&rig.fixture, "Loading...");
    rig.fixture.click(&more).settle();
    assert_eq!(rig.asked(), [], "one page is read at a time");
    said(&rig.fixture);
    rig.change(|view| view.stage = LibraryStage::MoreFailed(LibraryTrouble::Failed));
    assert_eq!(said(&rig.fixture), ["More pictures could not be loaded."]);
    assert!(has(&rig.fixture, "Lake 0"), "the pictures stay");
    click(&mut rig.fixture, "Try Again");
    assert_eq!(rig.asked(), [LibraryAction::LoadMore]);
    rig.change(|view| view.stage = LibraryStage::LoadingMore);
    said(&rig.fixture);
    rig.change(|view| (view.pictures, view.stage) = (lakes(8), LibraryStage::Complete));
    assert_eq!(said(&rig.fixture), ["3 pictures loaded"]);
    assert!(!has(&rig.fixture, "Load More"));
}

/// A refresh that fails leaves the pictures and offers another try.
#[trial]
fn the_pictures_stay_while_they_are_read_again() {
    let mut rig = Rig::new(view(|_| ()));
    rig.change(|view| view.stage = LibraryStage::Loading);
    assert!(has(&rig.fixture, "Lake 0") && !has(&rig.fixture, "Loading your pictures..."));
    rig.change(|view| view.stage = LibraryStage::Failed(LibraryTrouble::Failed));
    assert!(has(&rig.fixture, "Lake 0"));
    click(&mut rig.fixture, "Try Again");
    assert_eq!(rig.asked(), [LibraryAction::Refresh]);
}

#[trial]
fn an_empty_list_says_which_list_is_empty() {
    let empty = |shown: LibraryShown| {
        view(|view| {
            (view.pictures, view.shown) = (Vec::new(), shown);
            view.can_generate = true;
        })
    };
    let mut rig = Rig::new(empty(LibraryShown::AllPictures));
    assert!(names(&rig.fixture).contains("No pictures yet."));
    click(&mut rig.fixture, "Open Generate Image");
    assert_eq!(rig.asked(), [LibraryAction::OpenGenerate]);
    rig.change(|view| view.can_generate = false);
    assert!(!has(&rig.fixture, "Open Generate Image"), "an app without that panel does not offer it");
    for (shown, text) in [(sketches(), "There are no pictures in this folder."), (LibraryShown::NotInFolder, "outside your folders")] {
        let rig = Rig::new(empty(shown));
        assert!(names(&rig.fixture).contains(text) && !has(&rig.fixture, "Open Generate Image"), "{}", names(&rig.fixture));
    }
}

#[trial]
fn an_empty_page_with_more_after_it_offers_the_next_one() {
    let mut rig = Rig::new(view(|view| (view.pictures, view.stage) = (Vec::new(), LibraryStage::Loading)));
    rig.change(|view| view.stage = LibraryStage::More);
    assert!(!names(&rig.fixture).contains("No pictures yet."));
    assert_eq!(said(&rig.fixture), ["No pictures so far."]);
    click(&mut rig.fixture, "Load More");
    assert_eq!(rig.asked(), [LibraryAction::LoadMore]);
}

/// Pictures that could not be read are counted, and a list of nothing else is not called empty.
#[trial]
fn pictures_that_could_not_be_read_are_counted() {
    let mut rig = Rig::new(LibraryView::new());
    rig.change(|new| *new = view(|view| (view.pictures, view.unreadable) = (Vec::new(), 20)));
    assert_eq!(said(&rig.fixture), ["20 pictures could not be read."]);
    assert!(!names(&rig.fixture).contains("No pictures yet."));

    let shown = |rig: &Rig, text: &str| rig.fixture.texts().iter().any(|painted| painted.text == text);
    let mut rig = Rig::new(LibraryView::new());
    rig.change(|new| *new = view(|view| (view.unreadable, view.stage) = (1, LibraryStage::More)));
    assert_eq!(said(&rig.fixture), ["5 pictures loaded", "1 picture could not be read."]);
    assert!(shown(&rig, "1 picture could not be read."));
    rig.change(|view| view.stage = LibraryStage::LoadingMore);
    rig.change(|view| (view.pictures, view.stage) = (lakes(6), LibraryStage::Complete));
    assert_eq!(said(&rig.fixture), ["1 picture loaded"], "the next page had none");
    assert!(shown(&rig, "1 picture could not be read."));
}

#[trial]
fn a_lost_connection_keeps_the_pictures_it_has() {
    let offline = "You are offline. Your ArtCraft pictures need a connection.";
    let mut rig = Rig::new(LibraryView::new());
    rig.change(|view| (view.offline, view.stage) = (true, LibraryStage::Failed(LibraryTrouble::Failed)));
    assert_eq!(said(&rig.fixture), [offline]);
    click(&mut rig.fixture, "Try Again");
    assert_eq!(rig.asked(), [LibraryAction::Refresh]);
    rig.change(|view| view.stage = LibraryStage::Loading);
    click(&mut rig.fixture, "Try Again");
    assert_eq!(rig.asked(), [], "the list is read once at a time");
    rig.change(|view| view.stage = LibraryStage::Failed(LibraryTrouble::Failed));
    assert_eq!(said(&rig.fixture), [offline], "another try is answered once");

    let mut rig = Rig::new(view(|_| ()));
    rig.change(|view| view.offline = true);
    assert!(has(&rig.fixture, "Lake 0"));
    assert_eq!(said(&rig.fixture), ["You are offline. Placing a picture needs a connection."]);
    rig.change(|view| view.stage = LibraryStage::Failed(LibraryTrouble::Failed));
    assert_eq!(said(&rig.fixture), ["Your pictures could not be loaded."]);
    click(&mut rig.fixture, "Try Again");
    assert_eq!(rig.asked(), [LibraryAction::Refresh]);
}

/// The app can answer before the panel is shown again, and also with what the view held before.
#[trial]
fn an_answer_that_comes_at_once_is_announced() {
    let mut rig = Rig::new(view(|view| view.stage = LibraryStage::MoreFailed(LibraryTrouble::Failed)));
    said(&rig.fixture);
    click(&mut rig.fixture, "Try Again");
    assert_eq!(said(&rig.fixture), ["More pictures could not be loaded."]);

    // The view changes in the pass after the press.
    let asked = |action: LibraryAction, answer: fn(&mut LibraryView)| {
        let (view, seen) = (Rc::new(RefCell::new(view(|view| view.stage = LibraryStage::More))), Rc::new(Cell::new(false)));
        let (mut state, mut notices) = (LibraryState::new(), AccountNotices::new());
        let (given, done) = (view.clone(), seen.clone());
        let account = Account::SignedIn(mira(Balance::Known(512)));
        let mut fixture = Fixture::new(move |ui| {
            let asked = LibraryPanel::new(APP, &account, &given.borrow(), &mut state, &mut notices).show(ui);
            if asked.as_ref() == Some(&action) {
                answer(&mut given.borrow_mut());
                done.set(true);
            }
        });
        fixture.room(vec2(300.0, 700.0)).settle();
        (fixture, seen)
    };
    let (mut fixture, seen) = asked(LibraryAction::LoadMore, |view| view.pictures = lakes(8));
    click(&mut fixture, "Load More");
    assert!(seen.get());
    assert_eq!(said(&fixture), ["3 pictures loaded"]);
    let (mut fixture, seen) = asked(LibraryAction::Refresh, |view| view.pictures = lakes(2));
    click(&mut fixture, "Refresh");
    assert!(seen.get());
    assert_eq!(said(&fixture), ["2 pictures loaded"]);

    let mut rig = Rig::new(view(|view| view.folder_gone = true));
    said(&rig.fixture);
    click(&mut rig.fixture, "Show");
    click(&mut rig.fixture, "Sketches");
    let spoken = said(&rig.fixture);
    assert!(spoken.iter().any(|text| text == "This folder is no longer available."), "the next folder is gone as well: {spoken:?}");
}

#[trial]
fn a_folder_that_is_gone_is_announced_and_said_above_any_list() {
    let mut rig = Rig::new(view(|view| view.shown = sketches()));
    rig.change(|view| (view.shown, view.folder_gone, view.stage) = (LibraryShown::AllPictures, true, LibraryStage::Loading));
    assert_eq!(said(&rig.fixture), ["This folder is no longer available."]);
    assert!(has(&rig.fixture, "This folder is no longer available."));
    rig.change(|view| (view.pictures, view.stage) = (Vec::new(), LibraryStage::Complete));
    assert!(has(&rig.fixture, "This folder is no longer available."));
}

#[trial]
fn signed_out_the_panel_invites_and_shows_no_list() {
    let mut rig = Rig::of(Account::SignedOut(SignedOut::ByChoice), view(|_| ()));
    assert!(!has(&rig.fixture, "Show") && !has(&rig.fixture, "Lake 0") && !has(&rig.fixture, "Refresh"));
    assert!(names(&rig.fixture).contains("Sign in to see the pictures in your ArtCraft account."));
    click(&mut rig.fixture, "Sign In with Browser");
    assert_eq!(rig.asked(), [LibraryAction::Account(AccountAction::SignIn)]);
}

#[trial]
fn each_sign_in_that_ended_is_announced() {
    let signed_in = || Account::SignedIn(mira(Balance::Known(512)));
    let mut rig = Rig::new(view(|_| ()));
    for _ in 0..2 {
        rig.sign(signed_in());
        said(&rig.fixture);
        rig.sign(Account::SignedOut(SignedOut::Ended));
        assert!(!has(&rig.fixture, "Lake 0"), "no picture stays on screen");
        assert!(said(&rig.fixture).concat().contains("You were signed out of ArtCraft."));
    }
}

#[trial]
fn a_locked_storage_offers_its_own_buttons_until_its_notice_is_closed() {
    let mut rig = Rig::of(Account::Locked(name("mira")), LibraryView::new());
    assert!(!has(&rig.fixture, "Sign In with Browser"));
    click(&mut rig.fixture, "Try Again");
    assert_eq!(rig.asked(), [LibraryAction::Account(AccountAction::TryAgain)]);
    click(&mut rig.fixture, "Dismiss");
    click(&mut rig.fixture, "Sign In with Browser");
    assert_eq!(rig.asked(), [LibraryAction::Account(AccountAction::SignIn)]);
}

#[trial]
fn a_tile_is_named_by_its_title_or_its_day() {
    let made = DateTime { date: CalendarDate { year: 2026, month: 12, day: 12 }, hour: 10, minute: 42, second: 0 };
    let rig = Rig::new(view(|view| {
        view.pictures = vec![
            LibraryPicture::new(id(0)).title("Lake\u{202E} at dawn\n").made(made),
            LibraryPicture::new(id(1)).title(" \u{200B}").made(made),
            LibraryPicture::new(id(2)),
        ];
    }));
    assert!(has(&rig.fixture, "Lake at dawn"), "{}", names(&rig.fixture));
    assert!(has(&rig.fixture, "Picture"));
    let dated = names(&rig.fixture);
    let dated = dated.lines().find(|name| name.starts_with("Picture, ")).expect("the picture without a title");
    assert!(dated.contains("12") && dated.contains("2026") && dated.contains("10:42"), "{dated}");
}

#[trial]
fn small_pictures_are_wanted_once_for_the_tiles_in_view() {
    let mut rig = Rig::new(view(|view| {
        view.pictures = lakes(300);
        view.pictures[1] = view.pictures[1].clone().webp();
    }));
    let wanted = rig.wanted();
    assert!(wanted.contains(&id(0)) && wanted.len() < 100, "only the tiles in view: {}", wanted.len());
    assert!(!wanted.contains(&id(1)), "WebP has no small version");
    rig.fixture.idle(3).settle();
    assert_eq!(rig.wanted(), []);
    rig.state.borrow_mut().forget(&id(0));
    assert_eq!(rig.wanted(), [id(0)], "a load that was stopped is asked for again");
    rig.state.borrow_mut().give(id(0), SmallPicture::Failed);
    assert_eq!(rig.wanted(), []);
    click(&mut rig.fixture, "Refresh");
    assert_eq!(rig.wanted(), [id(0)], "Refresh tries the ones that failed again");
}

#[trial]
fn two_hundred_small_pictures_are_kept_at_most() {
    let mut rig = Rig::new(view(|view| view.pictures = lakes(400)));
    let small = rig.small();
    rig.give(&small);
    let grid = find(&rig.fixture, GRID);
    rig.fixture.access(AccessActionKind::Focus, &grid).settle();
    key(&mut rig.fixture, Key::ArrowRight);
    for _ in 0..60 {
        key(&mut rig.fixture, Key::PageDown);
        rig.give(&small);
    }
    assert!(has(&rig.fixture, "Lake 399"), "the end of the list is in view");
    // The first ones made place for the last ones, and the last ones are kept.
    rig.fixture.key(Key::Home, Modifiers::NONE).settle();
    assert!(rig.wanted().contains(&id(0)));
    let SmallPicture::Ready(texture) = &small else { unreachable!() };
    let kept = rig.fixture.ctx().tex_manager().read().meta(texture.id()).map(|meta| meta.retain_count);
    // One count is the trial's own.
    assert_eq!(kept, Some(201));
}

/// A large panel has more than 200 tiles in view, and each of them gets its small picture.
#[trial]
fn every_tile_in_view_gets_its_small_picture() {
    let mut rig = Rig::new(view(|view| view.pictures = lakes(400)));
    rig.room.set(vec2(2400.0, 1900.0));
    rig.fixture.room(vec2(2500.0, 2000.0)).settle();
    let first = rig.wanted();
    assert!(first.len() > 200, "{}", first.len());
    let small = rig.small();
    for id in &first {
        rig.state.borrow_mut().give(id.clone(), small.clone());
    }
    rig.fixture.idle(2).settle();
    assert_eq!(rig.wanted(), []);
}

#[trial]
fn nothing_of_an_account_is_left_for_the_next_one() {
    let mut rig = Rig::new(view(|_| ()));
    click(&mut rig.fixture, "Lake 1");
    let wanted = rig.wanted();
    assert!(!wanted.is_empty());
    rig.sign(Account::SignedIn(SignedIn::new(name("ola"), Balance::Known(1))));
    assert_eq!(rig.state.borrow().selected(), None);
    // A small picture of the first account arrives late.
    let small = rig.small();
    rig.state.borrow_mut().give(id(400), small);
    assert_eq!(rig.wanted(), wanted, "the small pictures are asked for again");
}

/// A hidden panel is not shown, so the app tells its state that the account changed.
#[trial]
fn the_state_of_a_hidden_panel_follows_the_account() {
    let mut rig = Rig::new(view(|_| ()));
    click(&mut rig.fixture, "Lake 1");
    let mut state = rig.state.borrow_mut();
    state.follow_account(&rig.account.borrow());
    assert_eq!(state.selected(), Some(&id(1)), "the same account");
    state.follow_account(&Account::SignedOut(SignedOut::ByChoice));
    assert_eq!(state.selected(), None);
    assert_eq!(state.take_wanted(), []);
}

#[trial]
fn the_selection_goes_with_its_picture() {
    let mut rig = Rig::new(view(|_| ()));
    click(&mut rig.fixture, "Lake 4");
    rig.change(|view| view.pictures.truncate(3));
    assert_eq!(rig.state.borrow().selected(), None);
    assert!(!has(&rig.fixture, "Place"));
}

/// The keyboard stays in the panel when the control it was on goes.
#[trial]
fn the_focus_moves_on_when_its_control_goes() {
    let mut rig = Rig::new(view(|_| ()));
    click(&mut rig.fixture, "Lake 1");
    press_by_keyboard(&mut rig.fixture, "Place");
    rig.change(|view| view.placing = LibraryPlacing::Downloading(id(1)));
    assert_eq!(focused(&rig.fixture), "Cancel");
    rig.change(|view| view.placing = LibraryPlacing::Placed(id(1)));
    let tile = focused(&rig.fixture);
    assert!(tile == GRID || tile == "Lake 1", "{tile}");

    let mut rig = Rig::new(view(|view| (view.pictures, view.stage) = (Vec::new(), LibraryStage::Failed(LibraryTrouble::Failed))));
    press_by_keyboard(&mut rig.fixture, "Try Again");
    rig.change(|view| view.stage = LibraryStage::Loading);
    assert_eq!(focused(&rig.fixture), "Refresh");

    let mut rig = Rig::new(view(|_| ()));
    press_by_keyboard(&mut rig.fixture, "Refresh");
    rig.sign(Account::SignedOut(SignedOut::ByChoice));
    assert_eq!(focused(&rig.fixture), "Sign in to see the pictures in your ArtCraft account.", "a screen reader reads what the button is for");
    key(&mut rig.fixture, Key::Tab);
    assert_eq!(focused(&rig.fixture), "Sign In with Browser");
}

/// Escape gives the keyboard back to the document, and the panel does not take it again.
#[trial]
fn escape_lets_the_keyboard_go() {
    let mut rig = Rig::new(view(|_| ()));
    press_by_keyboard(&mut rig.fixture, "Refresh");
    assert_eq!(focused(&rig.fixture), "Refresh");
    key(&mut rig.fixture, Key::Escape);
    rig.fixture.idle(4).settle();
    assert_eq!(focused(&rig.fixture), "");
}

/// With long names at a large text size, everything stays inside the panel and the footer below the tiles.
#[trial]
fn long_names_stay_inside_a_narrow_panel() {
    let long = "Drafts for the exhibition of paper boats, lighthouses and other things near the water";
    let mut rig = Rig::new(view(|view| {
        view.folders = LibraryFolders::Ready(vec![folder("s", long, 0)]);
        view.shown = sketches();
        view.pictures = vec![LibraryPicture::new(id(0)).title(long)];
        view.stage = LibraryStage::More;
    }));
    for scale in [1.0, 2.0] {
        rig.room.set(vec2(280.0, 600.0) * scale);
        rig.fixture.scale(Scale::new(scale)).room(vec2(800.0, 1300.0)).settle();
        click(&mut rig.fixture, long);
        let panel = Rect::from_min_size(find(&rig.fixture, GRID).rect.min, rig.room.get());
        let (grid, place) = (find(&rig.fixture, GRID).rect, find(&rig.fixture, "Place").rect);
        assert!(above(grid, place), "{grid:?} and {place:?}");
        for label in ["Refresh", "Show", LINK, "Place"] {
            let at = find(&rig.fixture, label).rect;
            assert!(at.right() <= panel.right() && at.width() > 0.0, "{label} at {scale}");
        }
        assert!(inside(find(&rig.fixture, long).rect, grid));
    }
}
