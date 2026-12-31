//! The picture panel, its dialogs and the row about the permission to send.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

use craft_artcraft_ui::{
    Account, AccountAction, AccountNotices, ArtCraftWords, Balance, CreditNews, CreditNewsKind, Draft, FailedBecause, GenerateAction, GeneratePanel,
    GenerateView, ModelChoice, ModelKey, Models, NewTryDialog, NewTryRequest, NotSaved, PermissionRow, PermissionShown, PictureId, Price,
    PrivateState, Question, QuestionRow, QuitDialog, QuitRequest, Reach, RecentPicture, RecentState, RecordTrouble, SendDialog, SendRequest,
    ShapeKey, SignOutDialog, SignedOut, SizeKey, StopWaitingDialog, StopWaitingRequest, Term, WebPage, Work,
};
use craft_behavior::dock::{Layout, Node, Workspace};
use craft_i18n::{CalendarDate, DateTime};
use craft_ui::buttons::Button;
use craft_ui::contract::{Bind, BodyCx, PlainData, Show as _, ShowContainer as _, Tracked};
use craft_ui::dialog::{DialogHost, DialogResult};
use craft_ui::docking::{DockConfig, DockPanels, PanelSpec, PanelSpecs};
use craft_ui::patterns::dock::DockArea;
use craft_ui::popover::Popover;
use craft_ui::runtime::env::{Direction, WordRows, WordSet as _, WordsOverride, with_env};
use craft_ui::runtime::overlay::open_popups;
use craft_ui::runtime::windows::WindowHost;
use craft_ui::testing::focus::AccessActionKind;
use craft_ui::testing::{Fixture, in_audit_run, pointer, trial};
use egui::{Key, Modifiers, Pos2, ViewportId, vec2};

use crate::support::{
    APP, DialogRig, OPENER, click, find, focused, has, inject_click, key, lines_read_left_to_right, mira, name, names, press_by_keyboard,
    press_by_screen_reader, said,
};

const FOX: &str = "A red fox asleep in tall grass";
const DESCRIBE: &str = "Describe the picture";
const GENERATE: &str = "Generate for 5 credits";
const BUY: &str = "Buy Credits on Website";
const MORE: &str = "More Actions";
const CLOSE_CREDIT: &str = "Dismiss credit notice";

const VISIBLE_UNTIL_SIGN_IN: &str = "Other people may be able to see your new picture until you sign in here again and it is made private.";
const VISIBLE_AT_FIRST: &str = "Other people may be able to see a new picture for a short time, until Sample App makes it private.";
const VISIBLE_FAILED: &str = "This picture could not be made private. Other people may be able to see it.";
const VISIBLE_IF_STARTED: &str = "If ArtCraft did start it, the picture is in your ArtCraft library, and other people may be able to see it.";

const fn day(day: u8) -> CalendarDate {
    CalendarDate { year: 2026, month: 12, day }
}

const fn at(date: CalendarDate, hour: u8, minute: u8) -> DateTime {
    DateTime { date, hour, minute, second: 0 }
}

fn id(text: &str) -> PictureId {
    PictureId::new(text)
}

fn known(credits: u64) -> Account {
    Account::SignedIn(mira(Balance::Known(credits)))
}

fn draft() -> Draft {
    let mut draft = Draft::default();
    draft.description = FOX.to_owned();
    draft.model = Some(ModelKey::new("sample"));
    draft.shape = Some(ShapeKey::new("square"));
    draft.size = Some(SizeKey::new("1K"));
    draft
}

/// Two models: the second one makes no square and only the largest size.
fn view() -> GenerateView {
    let shapes = |shapes: &[&str]| shapes.iter().map(|shape| ShapeKey::new(*shape)).collect::<Vec<_>>();
    let sizes = |sizes: &[&str]| sizes.iter().map(|size| SizeKey::new(*size)).collect::<Vec<_>>();
    let mut view = GenerateView::new(day(14));
    view.models = Models::Ready(vec![
        ModelChoice::new(ModelKey::new("sample"), "Sample Model", shapes(&["square", "3:2", "7:1"]), sizes(&["1K", "2K"]), 60),
        ModelChoice::new(ModelKey::new("second"), "Second Model", shapes(&["3:2"]), sizes(&["4K"]), 60),
    ]);
    view.price = Price::Known(5);
    view
}

fn with(change: impl FnOnce(&mut GenerateView)) -> GenerateView {
    let mut view = view();
    change(&mut view);
    view
}

fn finished(private: PrivateState) -> Work {
    Work::finished(id("new"), None, private, true)
}

fn question() -> Question {
    let mut question = Question::new(id("new"), 512);
    question.balance_now = Some(507);
    question.candidates = vec![QuestionRow::new("job", "Sample Model", at(day(14), 10, 42))];
    question
}

const fn used(pictures: u32, credits: u64, left: u64, low: Option<u64>) -> CreditNews {
    CreditNews::used(pictures, credits, Some(left), low)
}

/// The panel over what the trial changes.
struct PanelRig {
    fixture: Fixture,
    account: Rc<RefCell<Account>>,
    view: Rc<RefCell<GenerateView>>,
    draft: Rc<RefCell<Draft>>,
    notices: Rc<RefCell<AccountNotices>>,
    actions: Rc<RefCell<Vec<GenerateAction>>>,
}

impl PanelRig {
    fn new(account: Account, view: GenerateView) -> Self {
        let (account, view) = (Rc::new(RefCell::new(account)), Rc::new(RefCell::new(view)));
        let (draft, actions) = (Rc::new(RefCell::new(draft())), Rc::new(RefCell::new(Vec::new())));
        let (whose, what, typed, seen) = (account.clone(), view.clone(), draft.clone(), actions.clone());
        let notices = Rc::new(RefCell::new(AccountNotices::new()));
        let told = notices.clone();
        let mut fixture = Fixture::new(move |ui| {
            let (account, view) = (whose.borrow(), what.borrow());
            let action = GeneratePanel::new(APP, &account, &view, &mut typed.borrow_mut(), &mut told.borrow_mut()).show(ui);
            seen.borrow_mut().extend(action);
        });
        fixture.window(vec2(340.0, 1400.0)).frame(vec![egui::Event::WindowFocused(true)]);
        // Generate takes a press once its price has stood for a moment.
        fixture.settle().advance(1.0).idle(1).settle();
        PanelRig { fixture, account, view, draft, notices, actions }
    }

    fn change(&mut self, change: impl FnOnce(&mut GenerateView)) {
        change(&mut self.view.borrow_mut());
        self.fixture.idle(2).settle();
    }

    fn sign(&mut self, account: Account) {
        *self.account.borrow_mut() = account;
        self.fixture.idle(3).settle();
    }

    /// What was asked for since the last call.
    fn asked(&self) -> Vec<GenerateAction> {
        std::mem::take(&mut self.actions.borrow_mut())
    }

    /// Presses `label` and gives what the panel reports.
    #[track_caller]
    fn press(&mut self, label: &str) -> Vec<GenerateAction> {
        self.asked();
        click(&mut self.fixture, label);
        self.asked()
    }

    /// Whether the control named `label` takes no press.
    #[track_caller]
    fn disabled(&self, label: &str) -> bool {
        self.fixture.tree().is_disabled_key(find(&self.fixture, label).node)
    }

    /// What a screen reader adds to the name of `label`.
    #[track_caller]
    fn described(&self, label: &str) -> String {
        self.fixture.tree().description_of(find(&self.fixture, label).node).unwrap_or_default().to_owned()
    }
}

fn count(said: &[String], text: &str) -> usize {
    said.iter().filter(|said| said.contains(text)).count()
}

#[trial]
fn generate_gives_the_price_it_showed() {
    let mut rig = PanelRig::new(known(512), view());
    assert!(has(&rig.fixture, "5 credits. You will have 507 left."), "{}", names(&rig.fixture));
    assert_eq!(rig.press(GENERATE), [GenerateAction::generate(5)]);
    rig.change(|view| view.price = Price::Known(1));
    assert!(has(&rig.fixture, "1 credit. You will have 511 left."), "{}", names(&rig.fixture));
    rig.fixture.advance(1.0).idle(1).settle();
    assert_eq!(rig.press("Generate for 1 credit"), [GenerateAction::generate(1)]);
    rig.change(|view| view.price = Price::changed(5, 7));
    assert!(has(&rig.fixture, "The price changed from 5 to 7 credits."));
    rig.fixture.advance(1.0).idle(1).settle();
    assert_eq!(rig.press("Generate for 7 credits"), [GenerateAction::generate(7)]);
    rig.sign(Account::SignedIn(mira(Balance::Unknown(None))));
    rig.change(|view| view.price = Price::Known(5));
    assert!(has(&rig.fixture, "5 credits."), "the rest is not known: {}", names(&rig.fixture));
}

/// A press an automation client injected spends nothing, places nothing and opens nothing. The same press through a
/// screen reader is the person's.
#[trial]
fn only_a_person_can_spend_place_or_answer() {
    let state = |state| with(|view| view.recent = vec![RecentPicture::new(id("old"), "A paper boat", "Sample Model", at(day(14), 9, 0), state)]);
    let cases: Vec<(&str, GenerateView, GenerateAction)> = vec![
        (GENERATE, view(), GenerateAction::generate(5)),
        ("This Is Mine", with(|view| view.work = Work::Unsure(question())), GenerateAction::this_is_mine(id("new"), "job")),
        ("None of These...", with(|view| view.work = Work::Unsure(question())), GenerateAction::NoneOfThese(id("new"))),
        ("Place", with(|view| view.work = finished(PrivateState::Private)), GenerateAction::Place(id("new"))),
        ("Place", state(RecentState::Ready), GenerateAction::Place(id("old"))),
        ("Place and Trace", with(|view| view.work = finished(PrivateState::Private)), GenerateAction::PlaceAndTrace(id("new"))),
        ("Open on the Website", with(|view| view.work = Work::not_saved(id("new"), NotSaved::Download)), GenerateAction::OpenOnWebsite(id("new"))),
        ("Choose Folder...", with(|view| view.work = Work::not_saved(id("new"), NotSaved::Disk)), GenerateAction::ChooseFolder(id("new"))),
        ("Stop Waiting", with(|view| view.work = Work::making(id("new"), None, 5)), GenerateAction::StopWaiting),
        (BUY, view(), GenerateAction::Account(AccountAction::Open(WebPage::BuyCredits))),
    ];
    for (label, view, action) in cases {
        let mut rig = PanelRig::new(known(512), view);
        inject_click(&mut rig.fixture, label);
        assert_eq!(rig.asked(), [], "an injected press of {label}");
        press_by_screen_reader(&mut rig.fixture, label);
        assert_eq!(rig.asked(), [action], "a screen reader's press of {label}");
    }
    let mut rig = PanelRig::new(Account::SignedOut(SignedOut::ByChoice), view());
    inject_click(&mut rig.fixture, "Sign In with Browser");
    assert_eq!(rig.asked(), []);
    assert_eq!(rig.press("Sign In with Browser"), [GenerateAction::Account(AccountAction::SignIn)]);
}

/// Generate takes no press, says why, and still shows the price when it is known.
#[trial]
fn generate_is_disabled_with_its_reason() {
    let set = |change: fn(&mut GenerateView)| with(change);
    let busy = "One picture is being made. You can start another when it finishes.";
    let cases: Vec<(&str, GenerateView, u64, &str)> = vec![
        ("Generate", set(|view| (view.models, view.price) = (Models::Loading, Price::None)), 512, "Loading models..."),
        ("Generate", set(|view| (view.models, view.price) = (Models::Failed, Price::None)), 512, "The model list could not be loaded."),
        ("Generate", set(|view| view.price = Price::None), 512, "Checking the price..."),
        ("Generate", set(|view| view.price = Price::Checking), 512, "Checking the price..."),
        ("Generate", set(|view| view.price = Price::Unavailable), 512, "The price is not available right now, so nothing was sent."),
        (GENERATE, set(|_| ()), 3, "You need 2 more credits."),
        (GENERATE, set(|_| ()), 4, "You need 1 more credit."),
        (GENERATE, set(|view| view.work = Work::making(id("new"), Some(40), 5)), 507, busy),
        (GENERATE, set(|view| view.work = Work::Unsure(question())), 507, "Answer the question about your last picture first."),
        (GENERATE, set(|view| view.reach = Reach::Offline), 512, "You are offline."),
        (GENERATE, set(|view| view.reach = Reach::NotResponding), 512, "ArtCraft is not responding right now."),
        (
            GENERATE,
            set(|view| view.trouble = Some(RecordTrouble::NoFolder)),
            512,
            "Sample App cannot keep a record of pictures on this computer, so it cannot make one.",
        ),
    ];
    for (label, view, credits, why) in cases {
        let mut rig = PanelRig::new(known(credits), view);
        assert!(rig.disabled(label), "{why}");
        assert!(rig.described(label).contains(why), "{:?} says {why}", rig.described(label));
        assert_eq!(rig.press(label), [], "{why}");
    }
    type Change = fn(&mut Draft);
    let drafts: [(Change, &str); 4] = [
        (|draft| draft.description = "  ".to_owned(), "Describe the picture first."),
        (|draft| draft.description = "x".repeat(61), "The description is 1 character too long."),
        (|draft| draft.shape = None, "Choose a model, a shape and a size first."),
        (|draft| draft.model = Some(ModelKey::new("gone")), "This model is no longer offered. Choose another."),
    ];
    for (change, why) in drafts {
        let mut rig = PanelRig::new(known(512), view());
        assert!(!rig.disabled(GENERATE));
        change(&mut rig.draft.borrow_mut());
        rig.fixture.idle(2).settle();
        assert!(rig.disabled(GENERATE) && rig.described(GENERATE).contains(why), "{why}");
    }
    let locked = PanelRig::new(Account::Locked(name("mira")), view());
    assert!(locked.disabled(GENERATE) && locked.described(GENERATE).contains("Unlock your computer's password storage"));
}

/// The password storage locks while a failure shows. The panel shows the form then, so Generate stays with its reason, and
/// the failure is read when it shows.
#[trial]
fn a_locked_account_keeps_generate_after_a_failure() {
    let failure = "This picture could not be made.";
    let locked = Account::Locked(name("mira"));
    let mut rig = PanelRig::new(locked, with(|view| view.work = Work::failed(FailedBecause::Other, Some(5))));
    assert!(rig.disabled(GENERATE) && rig.described(GENERATE).contains("Unlock your computer's password storage"));
    assert!(!has(&rig.fixture, failure));
    let heard = |rig: &PanelRig| said(&rig.fixture).iter().filter(|text| text.contains(failure)).count();
    assert_eq!(heard(&rig), 0);
    *rig.account.borrow_mut() = known(512);
    rig.fixture.idle(2).settle();
    assert!(has(&rig.fixture, failure) && !has(&rig.fixture, GENERATE));
    assert_eq!(heard(&rig), 1);
}

/// While the app sends, the button takes no press and keeps the focus.
#[trial]
fn sending_takes_no_second_press() {
    let mut rig = PanelRig::new(known(512), view());
    press_by_keyboard(&mut rig.fixture, GENERATE);
    assert_eq!(rig.asked(), [GenerateAction::generate(5)]);
    rig.change(|view| view.work = Work::Sending);
    key(&mut rig.fixture, Key::Space);
    key(&mut rig.fixture, Key::Enter);
    assert_eq!(rig.asked(), [], "one press, one request");
    assert_eq!(focused(&rig.fixture), GENERATE);
    assert!(!has(&rig.fixture, "Stop Waiting"), "a request on its way cannot be stopped");
}

/// The app can be done with the first press before the second half of a double click arrives.
#[trial]
fn a_double_click_asks_for_one_picture() {
    let mut rig = PanelRig::new(known(512), view());
    assert_eq!(rig.press(GENERATE), [GenerateAction::generate(5)]);
    assert_eq!(rig.press(GENERATE), [], "the app has not answered yet");
    rig.change(|view| view.work = Work::Sending);
    rig.change(|view| (view.work, view.trouble) = (Work::Idle, Some(RecordTrouble::DiskFull)));
    assert_eq!(rig.press(GENERATE), [], "nothing was sent, and the button is back");
    rig.fixture.advance(1.0).idle(1).settle();
    assert_eq!(rig.press(GENERATE), [GenerateAction::generate(5)], "a new press");
}

/// A press agrees to the price the person saw, not to one that came under the pointer.
#[trial]
fn a_new_price_waits_before_it_takes_a_press() {
    let dearer = "Generate for 7 credits";
    let mut rig = PanelRig::new(known(512), view());
    rig.press(GENERATE);
    rig.change(|view| view.work = Work::Sending);
    // The check takes longer than a double click.
    rig.fixture.advance(1.0).idle(1).settle();
    rig.change(|view| (view.work, view.price) = (Work::Idle, Price::changed(5, 7)));
    assert_eq!(rig.press(dearer), []);
    rig.fixture.advance(1.0).idle(1).settle();
    assert_eq!(rig.press(dearer), [GenerateAction::generate(7)]);

    // The first price comes under the pointer, too.
    let mut rig = PanelRig::new(known(512), with(|view| view.price = Price::Checking));
    rig.change(|view| view.price = Price::Known(7));
    assert_eq!(rig.press(dearer), []);
    rig.fixture.advance(1.0).idle(1).settle();
    assert_eq!(rig.press(dearer), [GenerateAction::generate(7)]);

    // While a failure shows, the button does not.
    rig.change(|view| view.work = Work::failed(FailedBecause::Other, Some(7)));
    rig.change(|view| view.price = Price::Known(9));
    rig.fixture.advance(1.0).idle(1).settle();
    rig.change(|view| view.work = Work::Idle);
    assert_eq!(rig.press("Generate for 9 credits"), []);
}

/// The second half of a double click on Stop Waiting can land on Generate.
#[trial]
fn generate_waits_after_it_could_not_be_pressed() {
    let mut rig = PanelRig::new(known(512), view());
    rig.change(|view| view.work = Work::making(id("new"), None, 5));
    rig.fixture.advance(1.0).idle(1).settle();
    rig.change(|view| view.work = Work::Idle);
    assert_eq!(rig.press(GENERATE), []);
    rig.fixture.advance(1.0).idle(1).settle();
    assert_eq!(rig.press(GENERATE), [GenerateAction::generate(5)]);
}

/// The person holds the pointer or a key down while the price changes.
#[trial]
fn a_held_press_does_not_agree_to_a_new_price() {
    let dearer = "Generate for 7 credits";
    let mut rig = PanelRig::new(known(512), view());
    let at = find(&rig.fixture, GENERATE).rect.center();
    rig.fixture.frame(vec![pointer::moved(at), pointer::press(at)]);
    rig.change(|view| view.price = Price::Known(7));
    rig.fixture.advance(1.0).idle(1).settle();
    rig.fixture.frame(vec![pointer::release(at)]).settle();
    assert_eq!(rig.asked(), []);
    rig.fixture.advance(1.0).idle(1).settle();
    assert_eq!(rig.press(dearer), [GenerateAction::generate(7)]);
    // A press that begins too soon stays too soon, however late it ends. The next one counts.
    rig.fixture.advance(1.0).idle(1).settle();
    rig.change(|view| view.price = Price::Known(8));
    rig.fixture.frame(vec![pointer::moved(at), pointer::press(at)]).advance(1.0).idle(1);
    rig.fixture.frame(vec![pointer::release(at)]).settle();
    assert_eq!(rig.asked(), []);
    assert_eq!(rig.press("Generate for 8 credits"), [GenerateAction::generate(8)]);
    // The next one can begin in the frame after the release.
    rig.fixture.advance(1.0).idle(1).settle();
    rig.change(|view| view.price = Price::Known(9));
    rig.fixture.frame(vec![pointer::moved(at), pointer::press(at)]).advance(1.0).idle(1);
    rig.fixture.frame(vec![pointer::release(at)]).frame(vec![pointer::press(at)]).frame(vec![pointer::release(at)]).settle();
    assert_eq!(rig.asked(), [GenerateAction::generate(9)]);

    let enter = |pressed, repeat| egui::Event::Key { key: Key::Enter, physical_key: None, pressed, repeat, modifiers: Modifiers::NONE };
    let mut rig = PanelRig::new(known(512), view());
    let button = find(&rig.fixture, GENERATE);
    rig.fixture.access(AccessActionKind::Focus, &button).settle();
    rig.fixture.frame(vec![enter(true, false)]);
    assert_eq!(rig.asked(), [GenerateAction::generate(5)]);
    rig.change(|view| view.price = Price::changed(5, 7));
    for _ in 0..4 {
        rig.fixture.advance(1.0).frame(vec![enter(true, true)]);
    }
    rig.fixture.frame(vec![enter(false, false)]).settle();
    assert_eq!(rig.asked(), [], "the key is still down from the first press");
    rig.fixture.advance(1.0).idle(1).settle();
    rig.change(|view| view.price = Price::Known(8));
    rig.fixture.frame(vec![enter(true, false)]);
    for _ in 0..4 {
        rig.fixture.advance(1.0).frame(vec![enter(true, true)]);
    }
    rig.fixture.frame(vec![enter(false, false)]).settle();
    assert_eq!(rig.asked(), [], "the key went down too soon");
    rig.fixture.frame(vec![enter(true, false)]).frame(vec![enter(false, false)]).settle();
    assert_eq!(rig.asked(), [GenerateAction::generate(8)]);
}

/// A browser can leave out the release of a shortcut's letter.
#[trial]
fn a_letter_that_stays_down_does_not_stop_generate() {
    let mut rig = PanelRig::new(known(512), view());
    rig.fixture.frame(vec![egui::Event::Key { key: Key::A, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE }]);
    rig.change(|view| view.price = Price::Known(7));
    rig.fixture.advance(1.0).idle(1).settle();
    assert_eq!(rig.press("Generate for 7 credits"), [GenerateAction::generate(7)]);
}

/// A press on Generate closes a popup elsewhere in the window and still counts.
#[trial]
fn a_popup_beside_the_panel_does_not_stop_generate() {
    let (account, view, actions) = (known(512), view(), Rc::new(RefCell::new(Vec::new())));
    let (seen, mut draft, mut notices, mut open) = (actions.clone(), draft(), AccountNotices::new(), true);
    let popups = Rc::new(Cell::new(0));
    let listed = popups.clone();
    let mut fixture = Fixture::new(move |ui| {
        listed.set(open_popups(ui.ctx()).len());
        let part = |x, width| egui::UiBuilder::new().id_salt("part").max_rect(egui::Rect::from_min_size(egui::pos2(x, 0.0), vec2(width, 1400.0)));
        ui.scope_builder(part(0.0, 340.0), |ui| {
            seen.borrow_mut().extend(GeneratePanel::new(APP, &account, &view, &mut draft, &mut notices).show(ui));
        });
        ui.scope_builder(part(700.0, 200.0), |ui| {
            let opener = Button::new(OPENER).show(ui);
            Popover::new("Other", Bind::bound(&mut open)).opened_by(&opener).show(ui, |ui, _| {
                Button::new("Inside").show(ui);
            });
        });
    });
    fixture.window(vec2(1000.0, 1400.0)).frame(vec![egui::Event::WindowFocused(true)]);
    fixture.settle().advance(1.0).idle(1).settle();
    assert_eq!(popups.get(), 1, "the popup is open");
    let at = find(&fixture, GENERATE).rect.center();
    fixture.frame(vec![pointer::moved(at), pointer::press(at)]).idle(3).frame(vec![pointer::release(at)]).settle();
    assert_eq!(popups.get(), 0, "the press closed it");
    assert_eq!(actions.take(), [GenerateAction::generate(5)]);
}

/// A click that closes a menu of the panel can be the first half of a double click.
#[trial]
fn generate_waits_after_a_menu_closes() {
    let picture = RecentPicture::new(id("old"), "A paper boat", "Sample Model", at(day(14), 9, 0), RecentState::Ready);
    let mut rig = PanelRig::new(known(512), with(|view| view.recent = vec![picture]));
    assert_eq!(pick(&mut rig, "Show in Folder"), [GenerateAction::ShowInFolder(id("old"))]);
    assert_eq!(rig.press(GENERATE), []);
    rig.fixture.advance(1.0).idle(1).settle();
    assert_eq!(rig.press(GENERATE), [GenerateAction::generate(5)]);
}

/// The second half of a double click on the button that brings the panel back can land on Generate.
#[trial]
fn generate_waits_when_the_panel_comes_back() {
    let (account, view, actions, shows) = (known(512), view(), Rc::new(RefCell::new(Vec::new())), Rc::new(Cell::new(true)));
    let (seen, shown, mut draft, mut notices) = (actions.clone(), shows.clone(), draft(), AccountNotices::new());
    let mut fixture = Fixture::new(move |ui| {
        if shown.get() {
            seen.borrow_mut().extend(GeneratePanel::new(APP, &account, &view, &mut draft, &mut notices).show(ui));
        }
    });
    fixture.window(vec2(340.0, 1400.0)).frame(vec![egui::Event::WindowFocused(true)]);
    fixture.settle().advance(1.0).idle(1).settle();
    shows.set(false);
    fixture.idle(2).settle().advance(60.0).idle(1);
    shows.set(true);
    fixture.idle(2).settle();
    click(&mut fixture, GENERATE);
    assert_eq!(actions.take(), []);
    fixture.advance(1.0).idle(1).settle();
    click(&mut fixture, GENERATE);
    assert_eq!(actions.take(), [GenerateAction::generate(5)]);
}

/// The Generate Image panel, and another panel in the same tab group.
const PANELS: [&str; 2] = ["Generate Image", "Other Panel"];

#[derive(PlainData)]
struct DockSpecs;

impl PanelSpecs<usize> for DockSpecs {
    fn spec(&self, panel: &usize) -> PanelSpec {
        PanelSpec::new(PANELS[*panel])
    }
}

/// The panel in a dock.
struct Docked {
    draft: Draft,
    notices: AccountNotices,
    /// The dock repeats a settled panel instead of running it.
    repeats: bool,
    /// How often the panel ran.
    runs: usize,
    actions: Vec<GenerateAction>,
}

struct DockHost<'a>(&'a mut Docked);

impl DockPanels<usize> for DockHost<'_> {
    fn body(&mut self, panel: &usize, ui: &mut egui::Ui, _: &mut BodyCx<'_>) {
        if *panel != 0 {
            return;
        }
        let Docked { draft, notices, .. } = &mut *self.0;
        let action = GeneratePanel::new(APP, &known(512), &view(), draft, notices).show(ui);
        if !in_audit_run(ui.ctx()) {
            self.0.runs += 1;
            self.0.actions.extend(action);
        }
    }

    fn content(&self, _: &usize) -> Option<u64> {
        self.0.repeats.then_some(0)
    }
}

fn docked(repeats: bool) -> (Fixture, Rc<RefCell<Docked>>) {
    let panel = Docked { draft: draft(), notices: AccountNotices::new(), repeats, runs: 0, actions: Vec::new() };
    let panel = Rc::new(RefCell::new(panel));
    let (host, specs) = (panel.clone(), Tracked::new(DockSpecs));
    let mut workspace = Arc::new(Workspace::new(Layout::new(Some(Node::tabs(vec![0, 1], 0)), Vec::new())));
    let mut fixture = Fixture::new(move |ui| {
        let mut host = host.borrow_mut();
        DockArea::new("Dock", Bind::bound(&mut workspace), &specs, &mut DockHost(&mut host), DockConfig::default()).show(ui);
    });
    fixture.window(vec2(340.0, 1400.0)).frame(vec![egui::Event::WindowFocused(true)]);
    fixture.settle().advance(1.0).idle(2).settle();
    (fixture, panel)
}

/// A dock can repeat what a settled panel drew instead of running it. The panel was in view all the time then.
#[trial]
fn generate_takes_a_press_in_a_dock() {
    for repeats in [false, true] {
        let (mut fixture, panel) = docked(repeats);
        let button = find(&fixture, GENERATE);
        fixture.access(AccessActionKind::Focus, &button).settle().advance(1.0).idle(4);
        let runs = panel.borrow().runs;
        fixture.idle(5);
        assert_eq!(panel.borrow().runs == runs, repeats, "the dock repeats the panel: {repeats}");
        for press in ["key", "click", "screen reader"] {
            match press {
                "key" => key(&mut fixture, Key::Enter),
                "click" => click(&mut fixture, GENERATE),
                _ => press_by_screen_reader(&mut fixture, GENERATE),
            }
            assert_eq!(std::mem::take(&mut panel.borrow_mut().actions), [GenerateAction::generate(5)], "{press}, repeats: {repeats}");
            fixture.advance(1.0).idle(5).settle();
        }
    }
}

#[trial]
fn generate_waits_after_its_dock_tab_comes_back() {
    for repeats in [false, true] {
        let (mut fixture, panel) = docked(repeats);
        click(&mut fixture, PANELS[1]);
        assert!(!has(&fixture, GENERATE));
        fixture.advance(60.0).idle(2).settle();
        let tab = find(&fixture, PANELS[0]);
        fixture.click(&tab).idle(3);
        press_by_screen_reader(&mut fixture, GENERATE);
        assert_eq!(panel.borrow().actions, [], "repeats: {repeats}");
        fixture.advance(1.0).idle(2).settle();
        press_by_screen_reader(&mut fixture, GENERATE);
        assert_eq!(panel.borrow().actions, [GenerateAction::generate(5)], "repeats: {repeats}");
    }
}

#[trial]
fn image_trace_is_named_only_in_an_app_that_can_trace() {
    for can_trace in [true, false] {
        let rig = PanelRig::new(Account::SignedOut(SignedOut::Ended), with(|view| view.can_trace = can_trace));
        let names = names(&rig.fixture);
        assert!(names.contains("Pictures are placed as images."), "{names}");
        assert_eq!(names.contains("Image Trace"), can_trace, "{names}");
    }
}

/// A collapsed dock shows its panels in a popup.
#[trial]
fn a_panel_in_a_popup_makes_pictures() {
    let (account, mut view, actions) = (known(512), view(), Rc::new(RefCell::new(Vec::new())));
    let price = Rc::new(Cell::new(Price::Known(5)));
    let now = price.clone();
    let (seen, mut draft, mut notices, mut open) = (actions.clone(), draft(), AccountNotices::new(), true);
    let popups = Rc::new(Cell::new(0));
    let listed = popups.clone();
    let mut fixture = Fixture::new(move |ui| {
        listed.set(open_popups(ui.ctx()).len());
        view.price = now.get();
        let opener = Button::new(OPENER).show(ui);
        Popover::new("Dock", Bind::bound(&mut open)).opened_by(&opener).show(ui, |ui, _| {
            ui.allocate_ui(vec2(320.0, 900.0), |ui| {
                seen.borrow_mut().extend(GeneratePanel::new(APP, &account, &view, &mut draft, &mut notices).show(ui));
            });
        });
    });
    fixture.window(vec2(680.0, 1400.0)).frame(vec![egui::Event::WindowFocused(true)]);
    fixture.settle().advance(1.0).idle(1).settle();
    assert_eq!(popups.get(), 1, "the panel is in the popup");
    click(&mut fixture, GENERATE);
    assert_eq!(actions.take(), [GenerateAction::generate(5)]);
    fixture.advance(1.0).idle(1).settle();
    price.set(Price::Known(7));
    fixture.idle(2).settle();
    click(&mut fixture, "Generate for 7 credits");
    assert_eq!(actions.take(), [], "a new price waits here, too");
    fixture.advance(1.0).idle(1).settle();
    click(&mut fixture, "Shape");
    fixture.advance(1.0).idle(3).settle();
    assert_eq!(popups.get(), 2, "the list of the shapes is open");
    key(&mut fixture, Key::Escape);
    click(&mut fixture, "Generate for 7 credits");
    assert_eq!(actions.take(), [], "so does Generate after a menu closes");
}

/// Two panels do not stand in each other's way.
#[trial]
fn one_panel_offers_while_another_cannot() {
    let (account, view, drafts) = (known(512), view(), Rc::new(RefCell::new([draft(), Draft::default()])));
    let (actions, mut notices) = (Rc::new(RefCell::new(Vec::new())), AccountNotices::new());
    let seen = actions.clone();
    let mut fixture = Fixture::new(move |ui| {
        let half = ui.available_width() / 2.0;
        for (at, draft) in drafts.borrow_mut().iter_mut().enumerate() {
            let rect = egui::Rect::from_min_size(egui::pos2(half * at as f32, 0.0), vec2(half, 1400.0));
            ui.scope_builder(egui::UiBuilder::new().id_salt(at).max_rect(rect), |ui| {
                seen.borrow_mut().extend(GeneratePanel::new(APP, &account, &view, draft, &mut notices).show(ui));
            });
        }
    });
    fixture.window(vec2(680.0, 1400.0)).frame(vec![egui::Event::WindowFocused(true)]);
    fixture.settle().advance(1.0).idle(1).settle();
    assert!(!fixture.next_frame_asked(), "nothing is under way");
    click(&mut fixture, GENERATE);
    assert_eq!(actions.take(), [GenerateAction::generate(5)]);
}

/// A click made while the app is busy with a slow frame was made at the old price.
#[trial]
fn a_slow_frame_does_not_use_up_the_wait() {
    let mut rig = PanelRig::new(known(512), view());
    let at = find(&rig.fixture, GENERATE).rect.center();
    rig.asked();
    rig.view.borrow_mut().price = Price::Known(7);
    rig.fixture.idle(1).advance(2.0);
    rig.fixture.frame(vec![pointer::moved(at), pointer::press(at), pointer::release(at)]).settle();
    assert_eq!(rig.asked(), []);
    rig.fixture.advance(1.0).idle(1).settle();
    assert_eq!(rig.press("Generate for 7 credits"), [GenerateAction::generate(7)]);
}

#[trial]
fn generate_stays_in_place_while_the_price_changes() {
    for width in [280.0, 340.0] {
        let mut rig = PanelRig::new(known(512), view());
        rig.fixture.window(vec2(width, 900.0)).settle();
        let place = find(&rig.fixture, GENERATE).rect;
        for (price, label) in
            [(Price::Checking, "Generate"), (Price::Unavailable, "Generate"), (Price::None, "Generate"), (Price::Known(5), GENERATE)]
        {
            rig.change(|view| view.price = price);
            assert_eq!(find(&rig.fixture, label).rect, place, "{price:?} at {width}");
        }
        rig.change(|view| view.work = Work::making(id("new"), None, 5));
        assert_eq!(find(&rig.fixture, GENERATE).rect, place, "while a picture is made, at {width}");
    }
}

#[trial]
fn the_notices_come_one_at_a_time_in_order_and_are_said_once() {
    let mut rig = PanelRig::new(known(507), with(|view| view.work = finished(PrivateState::Private)));
    said(&rig.fixture);
    let ready = "Your picture is ready. It used 5 credits. You have 507 left.";
    rig.change(|view| view.credit = Some(used(1, 5, 507, None)));
    rig.fixture.advance(2.0).idle(2).settle();
    assert!(has(&rig.fixture, ready));
    assert_eq!(count(&said(&rig.fixture), ready), 1);
    let offline = "You are offline. Making pictures and opening your ArtCraft library need a connection. The rest of Sample App works as usual.";
    rig.change(|view| view.reach = Reach::Offline);
    assert!(has(&rig.fixture, offline) && !has(&rig.fixture, ready), "one at a time, the most pressing first");
    assert_eq!(count(&said(&rig.fixture), offline), 1);
    assert_eq!(rig.press("Try Again"), [GenerateAction::RetryConnection]);
    rig.change(|view| view.reach = Reach::Online);
    assert!(has(&rig.fixture, ready));
    assert_eq!(count(&said(&rig.fixture), ready), 0, "the person has heard it");
    assert_eq!(rig.press(CLOSE_CREDIT), [GenerateAction::Dismissed(CreditNewsKind::Used)]);
    rig.fixture.idle(2).settle();
    assert!(!has(&rig.fixture, ready));
    rig.change(|view| view.credit = Some(used(2, 1, 502, None)));
    assert!(has(&rig.fixture, "2 pictures are ready. They used 1 credit. You have 502 left."), "another picture is news: {}", names(&rig.fixture));
}

/// The account line, and the line about the website under the link and in the notice that sells credits.
#[trial]
fn the_name_keeps_its_sign_in_front_on_a_right_to_left_screen() {
    let lines = ["@mira", "Check that the website is signed in as @mira."];
    for credit in [None, Some(CreditNews::not_enough(5, 3, true))] {
        let mut rig = PanelRig::new(known(3), with(|view| view.credit = credit));
        rig.fixture.direction(Direction::Rtl).settle();
        lines_read_left_to_right(&mut rig.fixture, &lines);
    }
}

#[trial]
fn not_enough_credits_is_said_when_the_settings_stand_still() {
    let mut rig = PanelRig::new(known(3), view());
    said(&rig.fixture);
    rig.change(|view| view.credit = Some(CreditNews::not_enough(5, 3, true)));
    let text = "This picture costs 5 credits and you have 3. You need 2 more. A smaller size may cost less.";
    assert!(has(&rig.fixture, text), "{}", names(&rig.fixture));
    assert!(has(&rig.fixture, "Check that the website is signed in as @mira."), "the account that needs the credits is named");
    assert!(!has(&rig.fixture, CLOSE_CREDIT), "it stands while it is true");
    assert_eq!(count(&said(&rig.fixture), text), 0, "the person may still be choosing");
    rig.fixture.advance(1.5).idle(2).settle();
    assert_eq!(count(&said(&rig.fixture), text), 1);
    assert_eq!(rig.press(BUY), [GenerateAction::Account(AccountAction::Open(WebPage::BuyCredits))]);
    rig.change(|view| view.credit = Some(CreditNews::not_enough(5, 3, false)));
    assert!(!rig.fixture.texts().iter().any(|painted| painted.text.contains("A smaller size")), "there is none");
    rig.change(|view| view.credit = Some(CreditNews::not_enough(4, 3, false)));
    rig.fixture.advance(1.5).idle(2).settle();
    assert_eq!(count(&said(&rig.fixture), "This picture costs 4 credits and you have 3. You need 1 more."), 1, "another price is news");
}

#[trial]
fn low_credits_are_reported_once() {
    let mut rig = PanelRig::new(known(12), with(|view| view.credit = Some(CreditNews::low(12, 2))));
    assert!(has(&rig.fixture, "You have 12 credits left, enough for 2 pictures at these settings."), "{}", names(&rig.fixture));
    rig.fixture.idle(5).settle();
    assert_eq!(rig.asked(), [GenerateAction::LowShown]);
    assert_eq!(rig.press(CLOSE_CREDIT), [GenerateAction::Dismissed(CreditNewsKind::Low)]);
    // One notice tells of the picture and of the credits.
    let mut rig = PanelRig::new(known(7), with(|view| view.credit = Some(used(1, 5, 7, Some(1)))));
    let joined = "Your picture is ready. It used 5 credits. You have 7 left, enough for 1 more picture at these settings.";
    assert!(has(&rig.fixture, joined), "{}", names(&rig.fixture));
    rig.fixture.idle(5).settle();
    assert_eq!(rig.asked(), [GenerateAction::LowShown]);
    // The balance can arrive after the picture.
    let first = CreditNews::used(1, 5, None, None);
    let mut rig = PanelRig::new(known(7), with(|view| view.credit = Some(first)));
    assert_eq!(rig.asked(), []);
    said(&rig.fixture);
    rig.change(|view| view.credit = Some(used(1, 5, 7, Some(1))));
    assert_eq!(rig.asked(), [GenerateAction::LowShown]);
    assert_eq!(count(&said(&rig.fixture), joined), 1);
    // The person can have closed the notice by then. That the credits are low is news.
    let mut rig = PanelRig::new(known(7), with(|view| view.credit = Some(first)));
    assert_eq!(rig.press(CLOSE_CREDIT), [GenerateAction::Dismissed(CreditNewsKind::Used)]);
    rig.change(|view| view.credit = Some(used(1, 5, 7, Some(1))));
    assert!(has(&rig.fixture, joined));
    assert_eq!(rig.asked(), [GenerateAction::LowShown]);
    // Closed again, it stays closed when the price goes and another size has one.
    rig.press(CLOSE_CREDIT);
    said(&rig.fixture);
    rig.change(|view| view.credit = Some(used(1, 5, 7, None)));
    rig.change(|view| view.credit = Some(used(1, 5, 7, Some(2))));
    assert!(!has(&rig.fixture, CLOSE_CREDIT));
    assert_eq!((said(&rig.fixture), rig.asked()), (vec![], vec![]));
    // Another picture is news.
    rig.change(|view| view.credit = Some(used(2, 6, 6, Some(1))));
    assert_eq!(rig.asked(), [GenerateAction::LowShown]);
    // So are credits that get low after the person bought some.
    rig.press(CLOSE_CREDIT);
    rig.change(|view| view.credit = Some(used(2, 6, 506, None)));
    assert_eq!(rig.asked(), []);
    rig.change(|view| view.credit = Some(used(2, 6, 506, Some(2))));
    assert_eq!(rig.asked(), [GenerateAction::LowShown]);
}

#[trial]
fn a_notice_waits_until_the_person_lets_go() {
    let mut rig = PanelRig::new(known(12), view());
    let low = "You have 12 credits left, enough for 2 pictures at these settings.";
    let held = Pos2::new(170.0, 1100.0);
    rig.fixture.frame(vec![pointer::moved(held), pointer::press(held)]);
    rig.view.borrow_mut().credit = Some(CreditNews::low(12, 2));
    rig.fixture.idle(3);
    assert!(!has(&rig.fixture, low), "nothing moves under the pointer");
    assert_eq!(rig.asked(), []);
    rig.fixture.frame(vec![pointer::release(held)]).settle();
    assert!(has(&rig.fixture, low));
    assert_eq!(rig.asked(), [GenerateAction::LowShown]);
}

#[trial]
fn tab_goes_through_the_panel_from_top_to_bottom() {
    let pictures = [("one", RecentState::Ready), ("two", RecentState::NotDownloaded), ("three", RecentState::Failed)];
    let recent = pictures.map(|(name, state)| RecentPicture::new(id(name), name, "Sample Model", at(day(14), 10, 42), state));
    let mut rig = PanelRig::new(known(512), with(|view| view.recent = recent.to_vec()));
    let mut order = Vec::new();
    for _ in 0..15 {
        rig.fixture.key(Key::Tab, Modifiers::NONE).settle();
        order.push(focused(&rig.fixture));
    }
    let expected = [
        "Refresh",
        BUY,
        DESCRIBE,
        "Model",
        "Shape",
        "Size",
        "Open Folder",
        "Place",
        MORE,
        "Try Download Again",
        MORE,
        MORE,
        "Open Library on Website",
        GENERATE,
    ];
    let first = order.iter().position(|stop| stop == "Refresh").expect("Refresh is a stop");
    assert!(order[first..].starts_with(&expected.map(str::to_owned)), "{order:?}");
}

#[trial]
fn the_focus_stays_when_a_picture_finishes() {
    let mut rig = PanelRig::new(known(512), with(|view| view.work = Work::making(id("new"), Some(90), 5)));
    let field = find(&rig.fixture, DESCRIBE);
    rig.fixture.access(AccessActionKind::Focus, &field).settle();
    assert_eq!(focused(&rig.fixture), DESCRIBE);
    let place = find(&rig.fixture, DESCRIBE).rect;
    rig.change(|view| (view.work, view.credit) = (finished(PrivateState::Private), Some(used(1, 5, 507, None))));
    assert_eq!(focused(&rig.fixture), DESCRIBE, "the person may be typing");
    assert!(has(&rig.fixture, "Place") && place.is_positive());
}

/// Continue in Background shows the form, and the finished picture comes back.
#[trial]
fn the_form_comes_back_while_a_picture_is_made() {
    let mut rig = PanelRig::new(known(507), with(|view| view.work = Work::making(id("new"), Some(40), 5)));
    assert!(has(&rig.fixture, "5 credits were charged when this started."));
    assert_eq!(rig.press("Continue in Background"), [GenerateAction::ContinueInBackground]);
    rig.fixture.idle(2).settle();
    assert!(!has(&rig.fixture, "Making your picture..."));
    assert_eq!(focused(&rig.fixture), DESCRIBE, "the pressed button is gone");
    rig.change(|view| view.work = finished(PrivateState::Private));
    assert!(has(&rig.fixture, "Place"));
    let mut rig = PanelRig::new(known(507), with(|view| view.work = Work::making(id("new"), None, 1)));
    assert!(has(&rig.fixture, "1 credit was charged when this started."));
    assert_eq!(rig.press("Stop Waiting"), [GenerateAction::StopWaiting]);
}

#[trial]
fn a_failure_says_what_was_charged_and_leads_back_to_the_form() {
    let charged = "This picture was charged 5 credits when it started. The ArtCraft team handles refunds.";
    let refund = "If your credits went down, the ArtCraft team handles the refund.";
    let cases = [
        (FailedBecause::Rules, "The model refused this description.", "Change it and try again.", Some(charged)),
        (FailedBecause::Other, "This picture could not be made.", "Try again, or choose another model.", Some(charged)),
        (FailedBecause::Refused, "ArtCraft refused this request.", "Change the description or the settings and try again.", Some(refund)),
        (FailedBecause::NoCredits, "You no longer have enough credits for this.", "Nothing was made and nothing was charged.", None),
    ];
    for (why, title, text, charge) in cases {
        let mut rig = PanelRig::new(known(507), view());
        said(&rig.fixture);
        rig.change(|view| view.work = Work::failed(why, Some(5)));
        let all = names(&rig.fixture);
        assert!(all.contains(title) && all.contains(text), "{all}");
        assert_eq!([charged, refund].into_iter().find(|text| all.contains(text)), charge, "{why:?}");
        assert_eq!(has(&rig.fixture, "Get Help"), charge.is_some());
        assert_eq!(count(&said(&rig.fixture), title), 1, "it is said once");
        assert!(!has(&rig.fixture, GENERATE), "Try Again sends nothing: it leads to the form");
        assert_eq!(rig.press("Try Again"), [GenerateAction::BackToForm]);
        rig.change(|view| view.work = Work::Idle);
        assert_eq!(rig.draft.borrow().description, FOX);
        assert_eq!(focused(&rig.fixture), DESCRIBE);
    }
}

#[trial]
fn the_description_survives_a_sign_out_and_a_changed_price() {
    let mut rig = PanelRig::new(known(512), view());
    rig.change(|view| view.price = Price::changed(5, 7));
    assert_eq!(rig.draft.borrow().description, FOX);
    rig.sign(Account::SignedOut(SignedOut::Ended));
    assert!(has(&rig.fixture, "You are signed out of ArtCraft. Sign in to see your credits and make pictures."), "{}", names(&rig.fixture));
    assert!(!has(&rig.fixture, DESCRIBE));
    rig.sign(known(512));
    assert!(has(&rig.fixture, DESCRIBE));
    assert_eq!(*rig.draft.borrow(), draft());
}

/// Opens the menu of the one recent picture and gives the names of its items.
fn menu(rig: &mut PanelRig) -> Vec<String> {
    click(&mut rig.fixture, MORE);
    rig.fixture.advance(1.0).idle(3).settle();
    let items = rig.fixture.by_role(craft_ui::contract::Role::MENU_ITEM);
    items.into_iter().filter_map(|item| rig.fixture.tree().name_of(item.node).map(str::to_owned)).collect()
}

/// The button beside a picture, and what it reports.
type MainButton = Option<(&'static str, GenerateAction)>;

#[trial]
fn each_recent_picture_offers_what_can_be_done_with_it() {
    let (folder, website, remove) = ("Show in Folder", "Open on the Website", "Remove from List");
    let old = || id("old");
    let cases: Vec<(RecentState, &str, MainButton, Vec<&str>)> = vec![
        (RecentState::making(Some(40)), "Being made, 40%", None, vec!["Stop Waiting"]),
        (RecentState::Ready, "Ready", Some(("Place", GenerateAction::Place(old()))), vec!["Place and Trace", folder, remove]),
        (RecentState::Failed, "Failed", None, vec!["Try Again", remove]),
        (RecentState::Unsure, "May have been charged", None, vec!["Answer the Question..."]),
        (
            RecentState::NotDownloaded,
            "Could not be downloaded",
            Some(("Try Download Again", GenerateAction::DownloadAgain(old()))),
            vec![website, remove],
        ),
        (
            RecentState::NotSaved,
            "Could not be saved",
            Some(("Try Download Again", GenerateAction::DownloadAgain(old()))),
            vec!["Choose Folder...", website, remove],
        ),
        (RecentState::FileMissing, "File missing", Some(("Download Again", GenerateAction::DownloadAgain(old()))), vec![website, remove]),
    ];
    let mains = ["Place", "Try Download Again", "Download Again"];
    for (state, word, main, others) in cases {
        for private in [PrivateState::Private, PrivateState::Failed] {
            let picture = RecentPicture::new(old(), "A paper boat", "Sample Model", at(day(12), 9, 0), state).private(private);
            let mut rig = PanelRig::new(known(512), with(|view| view.recent = vec![picture]));
            if word.starts_with("Being made") {
                rig.change(|view| view.work = Work::making(old(), Some(40), 5));
            }
            let failed = private == PrivateState::Failed;
            let all = names(&rig.fixture);
            assert!(all.contains(word) && all.contains("Dec 12, 2026, Sample Model"), "{word}: {all}");
            assert_eq!(has(&rig.fixture, "Not private"), failed);
            for label in mains {
                assert_eq!(has(&rig.fixture, label), main.as_ref().is_some_and(|(main, _)| *main == label), "{word}: {label}");
            }
            if let Some((label, action)) = &main {
                assert_eq!(rig.press(label), std::slice::from_ref(action));
            }
            let expected: Vec<&str> = failed.then_some("Make Private").into_iter().chain(others.iter().copied()).collect();
            assert_eq!(menu(&mut rig), expected, "{word}");
        }
    }
}

/// Presses the item `label` of the menu of the one recent picture and gives what the panel reports.
fn pick(rig: &mut PanelRig, label: &str) -> Vec<GenerateAction> {
    menu(rig);
    let items = rig.fixture.by_role(craft_ui::contract::Role::MENU_ITEM);
    let item = items.into_iter().find(|item| rig.fixture.tree().name_of(item.node) == Some(label)).expect("the item");
    rig.asked();
    rig.fixture.click(&item).settle();
    rig.asked()
}

#[trial]
fn an_action_of_the_list_is_about_its_own_picture() {
    let old = |state| vec![RecentPicture::new(id("old"), "A paper boat", "Sample Model", at(day(14), 9, 0), state)];
    let mut rig = PanelRig::new(known(512), with(|view| (view.recent, view.work) = (old(RecentState::Failed), Work::making(id("new"), None, 5))));
    assert_eq!(pick(&mut rig, "Try Again"), [GenerateAction::TryAgain(id("old"))], "the picture under way is another one");
    // The app no longer waits for this one, so there is nothing to stop.
    let mut rig = PanelRig::new(known(512), with(|view| view.recent = old(RecentState::making(None))));
    assert!(!has(&rig.fixture, MORE));
    // It downloads another one, and this one is still being made.
    rig.change(|view| view.work = Work::making(id("new"), None, 5));
    assert!(!has(&rig.fixture, MORE), "Stop Waiting would end the wait for the other one");
    let mut rig = PanelRig::new(known(512), with(|view| (view.recent, view.can_trace) = (old(RecentState::Ready), false)));
    assert_eq!(menu(&mut rig), ["Show in Folder", "Remove from List"], "an app that cannot trace");
}

#[trial]
fn a_model_with_one_fixed_size_can_make_a_picture() {
    let fixed = ModelChoice::new(ModelKey::new("sample"), "Sample Model", vec![ShapeKey::new("square")], vec![], 60);
    let mut rig = PanelRig::new(known(512), with(|view| view.models = Models::Ready(vec![fixed])));
    rig.draft.borrow_mut().size = None;
    rig.fixture.idle(2).settle();
    assert_eq!(rig.press(GENERATE), [GenerateAction::generate(5)]);
}

/// What the person asked for ends with something to hear, also when nothing changed on screen.
#[trial]
fn the_end_of_a_try_is_said() {
    let offline = "You are offline.";
    let mut rig = PanelRig::new(Account::SignedIn(mira(Balance::Unknown(None))), with(|view| view.reach = Reach::Offline));
    assert_eq!(count(&said(&rig.fixture), offline), 1);
    assert_eq!(rig.press("Try Again"), [GenerateAction::RetryConnection]);
    assert_eq!(count(&said(&rig.fixture), offline), 0);
    rig.notices.borrow_mut().still_out_of_reach();
    rig.fixture.idle(2).settle();
    assert_eq!(count(&said(&rig.fixture), offline), 1, "the try failed, too");

    press_by_screen_reader(&mut rig.fixture, "Refresh");
    let reading = |refreshing| {
        let mut mira = mira(Balance::Unknown(None));
        mira.refreshing = refreshing;
        Account::SignedIn(mira)
    };
    rig.sign(reading(true));
    said(&rig.fixture);
    rig.sign(reading(false));
    assert_eq!(count(&said(&rig.fixture), offline), 1, "the reading failed");

    let mut rig = PanelRig::new(known(507), with(|view| view.models = Models::Failed));
    assert_eq!(rig.press("Try Again"), [GenerateAction::RetryModels]);
    rig.change(|view| view.models = Models::Loading);
    said(&rig.fixture);
    rig.change(|view| view.models = Models::Failed);
    assert_eq!(count(&said(&rig.fixture), "The model list could not be loaded."), 1);
}

/// The same failure after another try, and the same question about another picture, are told again.
#[trial]
fn a_failure_that_comes_back_is_said_again() {
    let mut rig = PanelRig::new(known(512), with(|view| view.trouble = Some(RecordTrouble::DiskFull)));
    let full = "Free some space and try again.";
    assert_eq!(count(&said(&rig.fixture), full), 1);
    rig.change(|view| view.work = Work::Sending);
    assert_eq!(count(&said(&rig.fixture), full), 0);
    rig.change(|view| view.work = Work::Idle);
    assert_eq!(count(&said(&rig.fixture), full), 1);

    let asks = "Did ArtCraft start this picture?";
    rig.change(|view| (view.trouble, view.work) = (None, Work::Unsure(question())));
    assert_eq!(count(&said(&rig.fixture), asks), 1);
    rig.change(|view| view.work = Work::Unsure(Question::new(id("another"), 507)));
    assert_eq!(count(&said(&rig.fixture), asks), 1);
}

#[trial]
fn a_paid_picture_is_told_while_another_notice_stands() {
    let ready = "Your picture is ready.";
    let mut rig = PanelRig::new(Account::SignedIn(mira(Balance::Unknown(None))), view());
    said(&rig.fixture);
    let first = CreditNews::used(1, 5, None, None);
    rig.change(|view| (view.work, view.credit) = (finished(PrivateState::Private), Some(first)));
    assert!(!rig.fixture.texts().iter().any(|painted| painted.text.starts_with(ready)), "one notice shows at a time");
    assert_eq!(count(&said(&rig.fixture), ready), 1);
    rig.sign(known(507));
    assert!(has(&rig.fixture, CLOSE_CREDIT));
    assert_eq!(count(&said(&rig.fixture), ready), 0, "it was said");
    rig.change(|view| view.credit = Some(used(1, 5, 507, None)));
    assert_eq!(count(&said(&rig.fixture), ready), 0, "the balance came later");
    rig.change(|view| view.credit = Some(used(2, 10, 502, None)));
    assert_eq!(said(&rig.fixture).len(), 1, "another picture");
}

/// While the app checks the price, it cannot say for how many pictures the credits are enough.
#[trial]
fn low_credits_are_not_news_again_after_a_price_check() {
    for closed in [false, true] {
        let mut rig = PanelRig::new(known(12), with(|view| view.credit = Some(CreditNews::low(12, 2))));
        assert_eq!(rig.asked(), [GenerateAction::LowShown]);
        if closed {
            rig.press(CLOSE_CREDIT);
        }
        said(&rig.fixture);
        rig.change(|view| (view.price, view.credit) = (Price::Checking, None));
        rig.change(|view| (view.price, view.credit) = (Price::Known(4), Some(CreditNews::low(12, 3))));
        assert_eq!(has(&rig.fixture, CLOSE_CREDIT), !closed);
        assert_eq!(count(&said(&rig.fixture), "You have 12 credits left"), 0);
        assert_eq!(rig.asked(), []);
        // With a price and enough credits, the notice is over. The next one is news.
        rig.change(|view| view.credit = None);
        rig.change(|view| view.credit = Some(CreditNews::low(12, 2)));
        assert_eq!(rig.asked(), [GenerateAction::LowShown]);
    }
}

/// After a sign-out, and after the person bought credits, low credits are news even without a price in between.
#[trial]
fn low_credits_are_news_after_a_sign_out_and_after_a_purchase() {
    let low = |credits| move |view: &mut GenerateView| (view.price, view.credit) = (Price::Known(5), Some(CreditNews::low(credits, 2)));
    let unknown = |price| move |view: &mut GenerateView| (view.price, view.credit) = (price, None);
    let mut rig = PanelRig::new(known(12), with(low(12)));
    assert_eq!(rig.asked(), [GenerateAction::LowShown]);
    rig.press(CLOSE_CREDIT);
    // The app leaves the news as it is.
    rig.sign(Account::SignedOut(SignedOut::Ended));
    rig.sign(known(12));
    assert!(has(&rig.fixture, CLOSE_CREDIT));
    assert_eq!(rig.asked(), [GenerateAction::LowShown]);
    rig.press(CLOSE_CREDIT);
    rig.change(unknown(Price::Checking));
    rig.sign(known(112));
    rig.change(low(112));
    assert!(has(&rig.fixture, CLOSE_CREDIT));
    assert_eq!(rig.asked(), [GenerateAction::LowShown]);
}

/// The picture and the balance belong to an account that is not there.
#[trial]
fn a_finished_picture_is_announced_only_to_a_signed_in_person() {
    let ready = "Your picture is ready.";
    for account in [Account::SignedOut(SignedOut::Ended), Account::Locked(name("mira"))] {
        let mut rig = PanelRig::new(known(512), view());
        rig.sign(account);
        said(&rig.fixture);
        rig.change(|view| view.credit = Some(used(1, 5, 507, None)));
        assert_eq!(count(&said(&rig.fixture), ready), 0);
        rig.sign(known(507));
        assert_eq!(count(&said(&rig.fixture), ready), 1);
    }
}

#[trial]
fn bought_credits_do_not_bring_a_closed_notice_back() {
    let mut rig = PanelRig::new(known(7), with(|view| view.credit = Some(used(1, 5, 7, None))));
    rig.press(CLOSE_CREDIT);
    rig.sign(known(507));
    rig.change(|view| view.credit = Some(used(1, 5, 507, None)));
    assert!(!has(&rig.fixture, CLOSE_CREDIT));
    rig.change(|view| view.credit = Some(used(1, 5, 502, None)));
    assert!(has(&rig.fixture, CLOSE_CREDIT), "another picture");
}

/// Two panels share what they remember. A press in one never moves the focus of the other.
#[trial]
fn a_press_in_one_panel_leaves_the_focus_of_another_alone() {
    let (account, view) = (known(512), Rc::new(RefCell::new(view())));
    let drafts = Rc::new(RefCell::new([draft(), draft()]));
    let (shown, typed, mut notices) = (view.clone(), drafts.clone(), AccountNotices::new());
    let mut fixture = Fixture::new(move |ui| {
        let half = ui.available_width() / 2.0;
        for (at, draft) in typed.borrow_mut().iter_mut().enumerate() {
            let rect = egui::Rect::from_min_size(egui::pos2(half * at as f32, 0.0), vec2(half, 1400.0));
            ui.scope_builder(egui::UiBuilder::new().id_salt(at).max_rect(rect), |ui| {
                GeneratePanel::new(APP, &account, &shown.borrow(), draft, &mut notices).show(ui);
            });
        }
    });
    fixture.window(vec2(680.0, 1400.0)).frame(vec![egui::Event::WindowFocused(true)]);
    fixture.settle().advance(1.0).idle(1).settle();
    press_by_keyboard(&mut fixture, GENERATE);
    fixture.idle(5).settle();
    assert_eq!(focused(&fixture), GENERATE);
    view.borrow_mut().work = Work::Sending;
    fixture.idle(5).settle();
    assert_eq!(focused(&fixture), GENERATE);

    // A button that goes in the second panel hands the focus on in that panel.
    view.borrow_mut().work = Work::making(id("new"), None, 5);
    fixture.idle(5).settle();
    let stop = find(&fixture, "Stop Waiting");
    fixture.access(AccessActionKind::Focus, &stop).settle();
    key(&mut fixture, Key::Tab);
    for _ in 0..40 {
        if focused(&fixture) == "Stop Waiting" {
            break;
        }
        key(&mut fixture, Key::Tab);
    }
    assert_eq!(focused(&fixture), "Stop Waiting");
    key(&mut fixture, Key::Space);
    view.borrow_mut().work = Work::Idle;
    fixture.idle(5).settle();
    fixture.frame(vec![egui::Event::Text("Z".to_owned())]).settle();
    let changed = drafts.borrow().each_ref().map(|typed| typed.description.contains('Z'));
    assert_eq!(changed, [false, true]);
}

#[trial]
fn a_search_in_the_account_says_what_it_found() {
    let none = "No picture from that time was found in your account.";
    let search = |looking: bool, candidates| {
        let mut question = Question::new(id("new"), 512);
        (question.looking, question.searched, question.candidates) = (looking, !looking, candidates);
        Work::Unsure(question)
    };
    // A search that failed found nothing out.
    let failed = |looking| {
        let mut question = Question::new(id("new"), 512);
        question.looking = looking;
        Work::Unsure(question)
    };
    let mut rig = PanelRig::new(known(507), with(|view| view.work = failed(false)));
    assert!(!has(&rig.fixture, none), "nobody has looked yet");
    rig.change(|view| view.work = failed(true));
    said(&rig.fixture);
    rig.change(|view| view.work = failed(false));
    let unread = "Your account could not be checked. Check again before you answer.";
    assert!(has(&rig.fixture, unread) && !has(&rig.fixture, none));
    assert_eq!(count(&said(&rig.fixture), unread), 1);

    rig.change(|view| view.work = search(true, vec![]));
    said(&rig.fixture);
    rig.change(|view| view.work = search(false, vec![]));
    assert!(has(&rig.fixture, none));
    assert_eq!(count(&said(&rig.fixture), none), 1);
    rig.change(|view| view.work = search(true, vec![]));
    assert!(!rig.fixture.texts().iter().any(|painted| painted.text == none), "it is looking again");
    rig.change(|view| view.work = search(false, question().candidates));
    assert_eq!(count(&said(&rig.fixture), "These pictures were started in your account"), 1);
}

#[trial]
fn a_button_that_goes_after_a_key_press_hands_the_focus_on() {
    let mut rig = PanelRig::new(known(512), view());
    press_by_keyboard(&mut rig.fixture, GENERATE);
    rig.change(|view| view.work = Work::Sending);
    assert_eq!(focused(&rig.fixture), GENERATE);
    rig.change(|view| view.work = Work::making(id("new"), None, 5));
    assert_eq!(focused(&rig.fixture), GENERATE, "it still tells why it cannot be pressed");
    press_by_keyboard(&mut rig.fixture, "Stop Waiting");
    rig.change(|view| view.work = Work::Idle);
    assert_eq!(focused(&rig.fixture), DESCRIBE);

    let mut rig = PanelRig::new(known(512), with(|view| view.price = Price::Unavailable));
    press_by_keyboard(&mut rig.fixture, "Try Again");
    rig.change(|view| view.price = Price::Checking);
    assert_eq!(focused(&rig.fixture), DESCRIBE);

    let mut rig = PanelRig::new(known(512), view());
    press_by_keyboard(&mut rig.fixture, GENERATE);
    rig.change(|view| view.work = Work::Sending);
    rig.change(|view| view.work = Work::failed(FailedBecause::Refused, None));
    assert_eq!(focused(&rig.fixture), "Try Again");
}

/// A sign-in that ends right after the press leaves no focus to give, and the panel comes to rest.
#[trial]
fn the_panel_rests_when_the_sign_in_ends_after_a_press() {
    let mut rig = PanelRig::new(known(512), with(|view| view.work = Work::making(id("new"), None, 5)));
    rig.press("Continue in Background");
    rig.sign(Account::SignedOut(SignedOut::Ended));
    rig.fixture.advance(5.0).idle(5).settle();
    assert!(!rig.fixture.next_frame_asked(), "nothing is under way");
}

#[trial]
fn a_picture_needs_an_open_document_to_be_placed() {
    let picture = RecentPicture::new(id("old"), "A paper boat", "Sample Model", at(day(14), 9, 0), RecentState::Ready);
    for (work, recent) in [(finished(PrivateState::Private), vec![]), (Work::Idle, vec![picture])] {
        let mut rig = PanelRig::new(known(512), with(|view| (view.work, view.recent, view.document_open) = (work, recent, false)));
        assert!(rig.disabled("Place") && rig.described("Place").contains("Open a document to place the picture."));
        assert_eq!(rig.press("Place"), []);
        rig.change(|view| view.document_open = true);
        assert!(!rig.disabled("Place"));
    }
}

#[trial]
fn a_model_without_the_chosen_shape_and_size_clears_them() {
    let mut rig = PanelRig::new(known(512), view());
    click(&mut rig.fixture, "Shape");
    rig.fixture.advance(1.0).idle(3).settle();
    let all = names(&rig.fixture);
    assert!(all.contains("Square") && all.contains("3:2") && !all.contains("7:1"), "a shape without a name is left out: {all}");
    key(&mut rig.fixture, Key::Escape);
    click(&mut rig.fixture, "Model");
    rig.fixture.advance(1.0).idle(3).settle();
    assert_eq!(rig.press("Second Model"), [GenerateAction::Changed]);
    let draft = rig.draft.borrow().clone();
    assert_eq!((draft.model, draft.shape, draft.size), (Some(ModelKey::new("second")), None, None));
    assert_eq!(draft.description, FOX);
}

#[trial]
fn looking_through_the_models_changes_nothing() {
    let mut rig = PanelRig::new(known(512), view());
    press_by_keyboard(&mut rig.fixture, "Model");
    rig.fixture.advance(1.0).idle(3).settle();
    rig.asked();
    for step in [Key::ArrowDown, Key::ArrowUp, Key::ArrowDown] {
        key(&mut rig.fixture, step);
    }
    assert_eq!((rig.asked(), rig.draft.borrow().clone()), (vec![], draft()));
    key(&mut rig.fixture, Key::Escape);
    rig.fixture.idle(3).settle();
    assert_eq!((rig.asked(), rig.draft.borrow().clone()), (vec![], draft()));
    press_by_keyboard(&mut rig.fixture, "Model");
    rig.fixture.advance(1.0).idle(3).settle();
    key(&mut rig.fixture, Key::ArrowDown);
    key(&mut rig.fixture, Key::Enter);
    assert_eq!(rig.asked(), [GenerateAction::Changed]);
    assert_eq!(rig.draft.borrow().model, Some(ModelKey::new("second")));
}

/// The person sees what they pay for: a shape that the list cannot name is not chosen.
#[trial]
fn a_shape_without_a_name_makes_no_picture() {
    let mut rig = PanelRig::new(known(512), view());
    rig.draft.borrow_mut().shape = Some(ShapeKey::new("7:1"));
    rig.fixture.idle(2).settle();
    assert!(rig.disabled(GENERATE));
}

#[trial]
fn old_news_about_the_credits_does_not_hide_the_price() {
    let old = CreditNews::not_enough(5, 3, true);
    let mut rig = PanelRig::new(known(3), with(|view| (view.credit, view.price) = (Some(old), Price::Unavailable)));
    assert_eq!(rig.press("Try Again"), [GenerateAction::RetryPrice]);
    // There is nothing to price while the shape is missing.
    rig.draft.borrow_mut().shape = None;
    rig.change(|view| view.price = Price::None);
    assert!(rig.described("Generate").contains("Choose a model, a shape and a size first."), "{}", rig.described("Generate"));
}

#[trial]
fn another_account_starts_afresh() {
    let mut rig = PanelRig::new(known(512), with(|view| view.work = Work::making(id("new"), None, 5)));
    rig.press("Continue in Background");
    assert!(!has(&rig.fixture, "Stop Waiting"));
    rig.sign(Account::SignedIn(craft_artcraft_ui::SignedIn::new(name("noor"), Balance::Known(40))));
    assert!(has(&rig.fixture, "Stop Waiting"));
}

#[trial]
fn a_new_price_is_said_after_the_person_asked_for_it() {
    let mut rig = PanelRig::new(known(512), with(|view| view.price = Price::Unavailable));
    said(&rig.fixture);
    assert_eq!(rig.press("Try Again"), [GenerateAction::RetryPrice]);
    rig.change(|view| view.price = Price::Checking);
    assert_eq!(said(&rig.fixture), Vec::<String>::new());
    rig.change(|view| view.price = Price::Known(5));
    assert_eq!(count(&said(&rig.fixture), "5 credits. You will have 507 left."), 1);
    rig.change(|view| view.price = Price::Checking);
    rig.change(|view| view.price = Price::Known(5));
    assert_eq!(said(&rig.fixture), Vec::<String>::new(), "a price the app read again by itself is no news");
}

/// The new price can arrive while the line above Generate still says that a picture is being made.
#[trial]
fn a_price_that_changed_at_the_press_is_said_once_the_line_shows_it() {
    let new_price = "The price changed from 5 to 7 credits.";
    let mut rig = PanelRig::new(known(512), with(|view| view.work = Work::Sending));
    said(&rig.fixture);
    rig.change(|view| view.price = Price::changed(5, 7));
    assert_eq!(count(&said(&rig.fixture), new_price), 0);
    rig.change(|view| view.work = Work::Idle);
    assert_eq!(count(&said(&rig.fixture), new_price), 1);
    rig.change(|view| view.work = Work::Sending);
    rig.change(|view| view.work = Work::Idle);
    assert_eq!(count(&said(&rig.fixture), new_price), 0, "it was said");
}

#[trial]
fn the_question_names_the_balance_and_the_candidates() {
    let mut rig = PanelRig::new(known(507), with(|view| view.work = Work::Unsure(question())));
    let all = names(&rig.fixture);
    for text in ["Did ArtCraft start this picture?", "Your balance was 512. It is now 507.", "Sample Model"] {
        assert!(all.contains(text), "{text}: {all}");
    }
    assert!(rig.described("This Is Mine").contains("Sample Model"), "the button says which one");
    assert_eq!(rig.press("Check Again"), [GenerateAction::CheckAgain(id("new"))]);
    let mut bare = Question::new(id("new"), 512);
    bare.looking = true;
    rig.change(|view| view.work = Work::Unsure(bare));
    let all = names(&rig.fixture);
    assert!(
        all.contains("Your balance was 512.") && !all.contains("It is now") && all.contains("Looking for the picture in your account..."),
        "{all}"
    );
    assert!(!has(&rig.fixture, "This Is Mine"));
}

/// Every text about a picture that other people may see stands with its cause, and not without it.
#[trial]
fn who_can_see_a_picture_is_said_where_it_matters() {
    let texts = [VISIBLE_UNTIL_SIGN_IN, VISIBLE_AT_FIRST, VISIBLE_FAILED, VISIBLE_IF_STARTED];
    let out = || Account::SignedOut(SignedOut::Ended);
    let cases: Vec<(Account, GenerateView, Option<&str>)> = vec![
        (known(512), view(), None),
        (known(512), with(|view| view.first_time = true), Some(VISIBLE_AT_FIRST)),
        (known(512), with(|view| view.work = finished(PrivateState::Private)), None),
        (known(512), with(|view| view.work = finished(PrivateState::Working)), None),
        (known(512), with(|view| view.work = finished(PrivateState::Failed)), Some(VISIBLE_FAILED)),
        (known(512), with(|view| view.work = Work::Unsure(question())), Some(VISIBLE_IF_STARTED)),
        (out(), view(), None),
        (out(), with(|view| view.left_visible = true), Some(VISIBLE_UNTIL_SIGN_IN)),
    ];
    for (account, view, expected) in cases {
        let rig = PanelRig::new(account, view);
        let shown: Vec<_> = texts.into_iter().filter(|text| has(&rig.fixture, text)).collect();
        assert_eq!(shown, expected.into_iter().collect::<Vec<_>>());
    }
    let mut rig = PanelRig::new(known(512), with(|view| view.work = finished(PrivateState::Failed)));
    assert_eq!(rig.press("Try Again"), [GenerateAction::MakePrivate(id("new"))]);

    let sign_out =
        |not_private| names(&DialogRig::open(SignOutDialog::new(APP, craft_artcraft_ui::Installation::Shared).not_private(not_private)).fixture);
    assert!(sign_out(true).contains(VISIBLE_UNTIL_SIGN_IN) && !sign_out(false).contains(VISIBLE_UNTIL_SIGN_IN));

    let quit = |making, not_private| names(&DialogRig::open(QuitDialog::new(APP, making, not_private)).fixture);
    let making = "It will be in Recent Pictures next time. Other people may be able to see it until Sample App opens again and makes it private.";
    let one = "A new picture is not private yet. Other people may be able to see it until Sample App opens again and makes it private.";
    let many = "3 new pictures are not private yet. Other people may be able to see them until Sample App opens again and makes them private.";
    for (state, expected) in [((true, 0), [true, false, false]), ((false, 1), [false, true, false]), ((true, 3), [true, false, true])] {
        let all = quit(state.0, state.1);
        assert_eq!([making, one, many].map(|text| all.contains(text)), expected, "{state:?}: {all}");
    }
    assert!(names(&DialogRig::open(NewTryDialog::new()).fixture).contains(VISIBLE_IF_STARTED));
}

#[trial]
fn the_footer_centers_its_text_in_a_wide_panel() {
    for (account, start) in [(known(512), "5 credits."), (Account::SignedOut(SignedOut::Ended), "Pictures are placed")] {
        let mut rig = PanelRig::new(account, view());
        rig.fixture.window(vec2(640.0, 1400.0)).idle(3).settle();
        let texts = rig.fixture.texts();
        let line = texts.iter().find(|painted| painted.text.starts_with(start)).expect("the line shows");
        assert!((line.rect.center().x - 320.0).abs() < 4.0, "{start}: {}", line.rect);
    }
    // A price that wraps has each of its lines in the middle, too.
    let mut rig = PanelRig::new(known(123_456_789_012_345), view());
    rig.fixture.window(vec2(200.0, 1400.0)).idle(3).settle();
    let texts = rig.fixture.texts();
    let lines: Vec<_> = texts.iter().filter(|painted| painted.text.starts_with("5 credits.")).collect();
    assert!(lines.iter().any(|line| line.rect.height() > 25.0), "it wraps: {lines:?}");
    assert!(lines.iter().all(|line| (line.rect.center().x - 100.0).abs() < 4.0), "{lines:?}");
}

#[trial]
fn trouble_with_the_records_is_said() {
    let mut rig = PanelRig::new(known(512), view());
    said(&rig.fixture);
    for (trouble, text) in [
        (RecordTrouble::DiskFull, "Free some space and try again."),
        (RecordTrouble::NotWritable, "Check that Sample App can write to its settings folder."),
    ] {
        rig.change(|view| view.trouble = Some(trouble));
        assert!(names(&rig.fixture).contains(text));
        assert_eq!(count(&said(&rig.fixture), text), 1);
        assert!(!rig.disabled(GENERATE), "a new press tries again");
    }
}

#[trial]
fn no_button_of_the_send_dialog_is_the_default() {
    let mut rig = DialogRig::open(SendDialog::new(APP, 5));
    assert!(names(&rig.fixture).contains("ArtCraft keeps your description and the finished picture in your account."));
    assert!(!["Cancel", "Send for 5 credits"].contains(&focused(&rig.fixture).as_str()), "the text has the focus: {}", focused(&rig.fixture));
    rig.wait();
    key(&mut rig.fixture, Key::Enter);
    assert!(rig.is_open::<SendDialog>(), "Enter sends nothing");
    key(&mut rig.fixture, Key::Escape);
    assert!(matches!(rig.answer::<SendDialog>(), Some(DialogResult::Ok(SendRequest::Cancel) | DialogResult::Cancel)));
    rig.fixture.idle(2).settle();
    assert_eq!(focused(&rig.fixture), OPENER);
}

#[trial]
fn send_waits_and_takes_only_a_persons_press() {
    let send = "Send for 1 credit";
    let mut rig = DialogRig::open(SendDialog::new(APP, 1));
    click(&mut rig.fixture, send);
    assert!(rig.is_open::<SendDialog>(), "the second half of a double click sends nothing");
    rig.wait();
    inject_click(&mut rig.fixture, send);
    assert!(rig.is_open::<SendDialog>(), "nor does an automation client");
    press_by_screen_reader(&mut rig.fixture, send);
    assert!(matches!(rig.answer::<SendDialog>(), Some(DialogResult::Ok(SendRequest::Send { term: Term::ThisTime, .. }))));

    let mut rig = DialogRig::open(SendDialog::new(APP, 1).term(Term::OneDay));
    rig.wait();
    click(&mut rig.fixture, "How long this permission lasts");
    rig.fixture.advance(1.0).idle(3).settle();
    inject_click(&mut rig.fixture, "Until I turn it off");
    click(&mut rig.fixture, send);
    assert!(
        matches!(rig.answer::<SendDialog>(), Some(DialogResult::Ok(SendRequest::Send { term: Term::OneDay, .. }))),
        "nor does it change the permission"
    );

    let mut rig = DialogRig::open(SendDialog::new(APP, 1));
    rig.wait();
    click(&mut rig.fixture, "How long this permission lasts");
    rig.fixture.advance(1.0).idle(3).settle();
    click(&mut rig.fixture, "For one hour");
    click(&mut rig.fixture, send);
    assert!(matches!(rig.answer::<SendDialog>(), Some(DialogResult::Ok(SendRequest::Send { term: Term::OneHour, .. }))));
}

/// Automation points at another permission in the list, and the person's next key does not pick it.
#[trial]
fn automation_leaves_no_permission_behind() {
    const TERM: &str = "How long this permission lasts";
    const ALWAYS: &str = "Until I turn it off";
    let by = ["wheel", "arrow", "letter", "pointer"];
    let point = |fixture: &mut Fixture, by: &str| {
        let host = WindowHost::of(fixture.ctx());
        let (root, plain) = (ViewportId::ROOT, craft_keymap::Mods::NONE);
        match by {
            "wheel" => host.inject_wheel(root, find(fixture, TERM).rect.center(), vec2(0.0, -1.0), egui::MouseWheelUnit::Line, plain),
            "arrow" => host.inject_key(root, craft_keymap::Key::Down, plain, false),
            "letter" => host.inject_text(root, "u"),
            _ => host.inject_move(root, find(fixture, ALWAYS).rect.center(), plain, 0.0),
        }
        fixture.run_injected();
    };
    let mut changed = Vec::new();
    for by in by {
        for (opened, then) in [(false, None), (false, Some(Key::Enter)), (true, Some(Key::Tab)), (true, Some(Key::Enter))] {
            if by == "pointer" && !opened {
                continue;
            }
            let mut rig = DialogRig::open(SendDialog::new(APP, 1).term(Term::OneHour));
            rig.wait();
            let list = find(&rig.fixture, TERM);
            rig.fixture.access(AccessActionKind::Focus, &list).settle();
            if opened {
                key(&mut rig.fixture, Key::Space);
                rig.wait();
            }
            point(&mut rig.fixture, by);
            rig.wait();
            assert_eq!(focused(&rig.fixture), TERM, "{by}, opened: {opened}: the list keeps the focus");
            if let Some(then) = then {
                key(&mut rig.fixture, then);
                rig.wait();
            }
            if has(&rig.fixture, ALWAYS) {
                key(&mut rig.fixture, Key::Escape);
                rig.wait();
            }
            press_by_screen_reader(&mut rig.fixture, "Send for 1 credit");
            let answer = rig.answer::<SendDialog>();
            if !matches!(answer, Some(DialogResult::Ok(SendRequest::Send { term: Term::OneHour, .. }))) {
                changed.push((by, opened, then, answer));
            }
        }
    }
    assert!(changed.is_empty(), "how, opened, the person's key, answer: {changed:#?}");

    // The person only looks at another permission, and automation closes the list.
    let mut rig = DialogRig::open(SendDialog::new(APP, 1).term(Term::OneHour));
    rig.wait();
    let list = find(&rig.fixture, TERM);
    rig.fixture.access(AccessActionKind::Focus, &list).settle();
    key(&mut rig.fixture, Key::Space);
    key(&mut rig.fixture, Key::ArrowDown);
    point(&mut rig.fixture, "pointer");
    rig.wait();
    press_by_screen_reader(&mut rig.fixture, "Send for 1 credit");
    assert!(matches!(rig.answer::<SendDialog>(), Some(DialogResult::Ok(SendRequest::Send { term: Term::OneHour, .. }))));

    // The wheel over the closed list changes nothing, so Send always sends the permission that shows.
    let mut rig = DialogRig::open(SendDialog::new(APP, 1).term(Term::OneHour));
    rig.wait();
    let (list, send) = (find(&rig.fixture, TERM).rect.center(), find(&rig.fixture, "Send for 1 credit").rect.center());
    rig.fixture.frame(vec![pointer::moved(list)]).frame(vec![pointer::wheel_lines(-1.0)]).idle(1);
    assert!(!names(&rig.fixture).contains("For one day"));
    rig.fixture.frame(vec![pointer::moved(send), pointer::press(send)]).frame(vec![pointer::release(send)]).settle();
    assert!(matches!(rig.answer::<SendDialog>(), Some(DialogResult::Ok(SendRequest::Send { term: Term::OneHour, .. }))));

    // The list still takes the person's own pick.
    let mut rig = DialogRig::open(SendDialog::new(APP, 1).term(Term::OneHour));
    rig.wait();
    let list = find(&rig.fixture, TERM);
    rig.fixture.access(AccessActionKind::Focus, &list).settle();
    point(&mut rig.fixture, "arrow");
    rig.wait();
    click(&mut rig.fixture, TERM);
    rig.wait();
    click(&mut rig.fixture, ALWAYS);
    click(&mut rig.fixture, "Send for 1 credit");
    assert!(matches!(rig.answer::<SendDialog>(), Some(DialogResult::Ok(SendRequest::Send { term: Term::UntilTurnedOff, .. }))));
}

/// The panel can stand in a popup that stays open under the dialog, as in a collapsed dock.
#[trial]
fn automation_does_not_move_the_focus_to_the_permission() {
    let (host, popups, mut open) = (Rc::new(RefCell::new(DialogHost::new())), Rc::new(Cell::new(0)), true);
    let (shown, listed) = (host.clone(), popups.clone());
    let mut fixture = Fixture::new(move |ui| {
        listed.set(open_popups(ui.ctx()).len());
        let opener = Button::new(OPENER).show(ui);
        Popover::new("Dock", Bind::bound(&mut open)).stays_under_modal().opened_by(&opener).show(ui, |ui, _| {
            Button::new("Inside").show(ui);
        });
        shown.borrow_mut().run(ui);
    });
    fixture.window(vec2(900.0, 700.0)).frame(vec![egui::Event::WindowFocused(true)]);
    fixture.settle();
    host.borrow_mut().open(SendDialog::new(APP, 1));
    fixture.idle(3).settle().advance(1.0).idle(1).settle();
    assert_eq!(popups.get(), 1, "the popup is still open");
    let cancel = find(&fixture, "Cancel");
    fixture.access(AccessActionKind::Focus, &cancel).settle();
    WindowHost::of(fixture.ctx()).inject_move(ViewportId::ROOT, Pos2::new(5.0, 690.0), craft_keymap::Mods::NONE, 0.0);
    fixture.run_injected().idle(2).settle();
    assert_eq!(focused(&fixture), "Cancel");
}

/// Opens `dialog` and checks that `stay` has the focus, that `go` waits and takes no injected press, and that Escape
/// answers. Gives the answers to Escape and to `go`.
fn answers<D: craft_ui::dialog::StackDialog>(dialog: fn() -> D, stay: &str, go: &str) -> [Option<DialogResult<D::Result>>; 2] {
    let mut rig = DialogRig::open(dialog());
    assert_eq!(focused(&rig.fixture), stay);
    key(&mut rig.fixture, Key::Escape);
    let left = rig.answer::<D>();
    let mut rig = DialogRig::open(dialog());
    click(&mut rig.fixture, go);
    assert!(rig.is_open::<D>(), "{go} waits");
    rig.wait();
    inject_click(&mut rig.fixture, go);
    assert!(rig.is_open::<D>(), "{go} takes no injected press");
    click(&mut rig.fixture, go);
    [left, rig.answer::<D>()]
}

#[trial]
fn the_dialogs_that_give_up_start_on_the_safe_answer() {
    use DialogResult::Ok;
    let stop = answers(StopWaitingDialog::new, "Keep Waiting", "Stop Waiting");
    assert!(matches!(stop, [Some(Ok(StopWaitingRequest::Keep)), Some(Ok(StopWaitingRequest::Stop))]));
    let new_try = answers(NewTryDialog::new, "Cancel", "Allow a New Try");
    assert!(matches!(new_try, [Some(Ok(NewTryRequest::Cancel)), Some(Ok(NewTryRequest::Allow))]));
    let quit = answers(|| QuitDialog::new(APP, true, 0), "Cancel", "Quit");
    assert!(matches!(quit, [Some(Ok(QuitRequest::Cancel)), Some(Ok(QuitRequest::Quit))]));
}

#[trial]
fn a_link_keeps_the_focus_when_the_language_changes() {
    let (account, view) = (Account::SignedOut(SignedOut::ByChoice), view());
    let (mut draft, mut notices, other) = (draft(), AccountNotices::new(), Rc::new(Cell::new(false)));
    let long = other.clone();
    let mut fixture = Fixture::new(move |ui| {
        let word = ArtCraftWords::WORDS.iter().copied().find(|word| word.id == "artcraft.aboutCredits").expect("the word");
        let rows = if long.get() { WordRows::new().row(word, "Zu den Credits") } else { WordRows::new() };
        with_env(
            ui,
            |overrides| overrides.words = Some(WordsOverride::Overlay(rows)),
            |ui| GeneratePanel::new(APP, &account, &view, &mut draft, &mut notices).show(ui),
        );
    });
    fixture.window(vec2(640.0, 900.0)).frame(vec![egui::Event::WindowFocused(true)]);
    fixture.settle();
    let link = find(&fixture, "About Credits");
    fixture.access(AccessActionKind::Focus, &link).settle();
    assert_eq!(focused(&fixture), "About Credits");
    other.set(true);
    fixture.idle(3).settle();
    assert_eq!(focused(&fixture), "Zu den Credits");
}

#[trial]
fn get_help_leaves_the_question_open() {
    let mut rig = DialogRig::open(NewTryDialog::new());
    inject_click(&mut rig.fixture, "Get Help");
    assert_eq!(rig.with(NewTryDialog::take_request), None);
    click(&mut rig.fixture, "Get Help");
    assert_eq!(rig.with(NewTryDialog::take_request), Some(NewTryRequest::Help));
    assert_eq!(rig.with(NewTryDialog::take_request), None, "one press opens one page");
    assert!(rig.is_open::<NewTryDialog>());
}

#[trial]
fn the_permission_row_can_turn_it_off() {
    let rows = [
        (PermissionShown::NotGiven, "Not given", false),
        (PermissionShown::Until(at(day(14), 11, 42)), "Until 11:42", true),
        (PermissionShown::Until(at(day(15), 11, 42)), "Dec 15", true),
        (PermissionShown::UntilTurnedOff, "Until", true),
    ];
    for (shown, text, given) in rows {
        let off = Rc::new(RefCell::new(0));
        let seen = off.clone();
        let mut fixture = Fixture::new(move |ui| *seen.borrow_mut() += usize::from(PermissionRow::new(shown, day(14)).show(ui)));
        fixture.settle();
        assert!(names(&fixture).contains(text), "{}", names(&fixture));
        assert_eq!(has(&fixture, "Turn Off"), given);
        if given {
            inject_click(&mut fixture, "Turn Off");
            assert_eq!(*off.borrow(), 0, "automation does not change the permission");
            click(&mut fixture, "Turn Off");
            assert_eq!(*off.borrow(), 1);
        }
    }
}
