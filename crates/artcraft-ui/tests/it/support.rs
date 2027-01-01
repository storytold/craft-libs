//! What the trials share: a fixture that reads names, descriptions and announcements, one showing the account page and
//! row, and one hosting a dialog behind the button that opens it.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use craft_artcraft_ui::{Account, AccountAction, AccountName, AccountNotices, AccountPage, AccountRow, Balance, Installation, SignedIn};
use craft_behavior::PointerButton;
use craft_i18n::strip_isolates;
use craft_ui::buttons::Button;
use craft_ui::contract::{Props as _, Show as _};
use craft_ui::dialog::{DialogHost, DialogResult, StackDialog};
use craft_ui::runtime::env::{WordRows, WordsOverride, with_env};
use craft_ui::runtime::windows::WindowHost;
use craft_ui::sections::DialogButtonLook;
use craft_ui::style::Variant;
use craft_ui::testing::focus::AccessActionKind;
use craft_ui::testing::{Fixture, Target};
use egui::{Event, Key, Modifiers, Shape, ViewportId, vec2};

pub const APP: &str = "Sample App";

pub fn name(user: &str) -> AccountName {
    AccountName::new(user).expect("a name that can be shown")
}

pub fn mira(balance: Balance) -> SignedIn {
    SignedIn::new(name("mira"), balance)
}

/// The control or text named `label`.
#[track_caller]
pub fn find(fixture: &Fixture, label: &str) -> Target {
    let tree = fixture.tree();
    let names = || tree.keys().into_iter().filter_map(|key| tree.name_of(key).map(str::to_owned)).collect::<Vec<_>>();
    fixture.by_label(label).unwrap_or_else(|| panic!("nothing is named `{label}`: {:?}", names()))
}

pub fn has(fixture: &Fixture, label: &str) -> bool {
    fixture.by_label(label).is_some()
}

/// All names on screen as one text.
pub fn names(fixture: &Fixture) -> String {
    let tree = fixture.tree();
    tree.keys().into_iter().filter_map(|key| tree.name_of(key).map(str::to_owned)).collect::<Vec<_>>().join("\n")
}

/// The painted texts that hold an account's name: each as it is written, and as its letters stand on screen from left to
/// right, row by row. Both are without spaces, which a wrapped line drops, and without marks that draw nothing.
pub fn names_as_drawn(fixture: &mut Fixture) -> Vec<(String, String)> {
    let plain = |text: String| strip_isolates(&text).chars().filter(|letter| !letter.is_whitespace()).collect::<String>();
    let shapes = fixture.frame_shapes();
    let texts = shapes.iter().filter_map(|shape| match shape {
        Shape::Text(shown) if shown.galley.text().contains('@') => Some(&shown.galley),
        _ => None,
    });
    texts
        .map(|galley| {
            let drawn = galley.rows.iter().flat_map(|placed| {
                let mut glyphs: Vec<_> = placed.row.glyphs.iter().map(|glyph| (glyph.pos.x, glyph.chr)).collect();
                glyphs.sort_by(|a, b| a.0.total_cmp(&b.0));
                glyphs.into_iter().map(|(_, letter)| letter)
            });
            (plain(galley.text().to_owned()), plain(drawn.collect()))
        })
        .collect()
}

/// On a screen that runs right to left, each of the English `lines` is painted, reads from left to right and is the
/// accessible name of its text as it is written, without marks.
#[track_caller]
pub fn lines_read_left_to_right(fixture: &mut Fixture, lines: &[&str]) {
    reads_left_to_right(fixture, lines);
    for line in lines {
        find(fixture, line);
    }
}

/// On a screen that runs right to left, each of the English `lines` is painted and reads from left to right.
#[track_caller]
pub fn reads_left_to_right(fixture: &mut Fixture, lines: &[&str]) {
    let drawn = names_as_drawn(fixture);
    for line in lines {
        let line = line.replace(' ', "");
        let (_, shown) = drawn.iter().find(|(written, _)| *written == line).unwrap_or_else(|| panic!("no `{line}` in {drawn:?}"));
        assert_eq!(*shown, line);
    }
}

#[track_caller]
pub fn click(fixture: &mut Fixture, label: &str) {
    let target = find(fixture, label);
    fixture.click(&target).settle();
}

/// Presses `label` as a screen reader does.
#[track_caller]
pub fn press_by_screen_reader(fixture: &mut Fixture, label: &str) {
    let target = find(fixture, label);
    fixture.access(AccessActionKind::Click, &target).settle();
}

/// Focuses `label` and presses it with the Space bar.
#[track_caller]
pub fn press_by_keyboard(fixture: &mut Fixture, label: &str) {
    let target = find(fixture, label);
    fixture.access(AccessActionKind::Focus, &target).settle();
    assert_eq!(focused(fixture), label, "the keyboard reaches it");
    key(fixture, Key::Space);
}

/// Presses `label` as an automation client's injected click.
#[track_caller]
pub fn inject_click(fixture: &mut Fixture, label: &str) {
    let at = find(fixture, label).rect.center();
    WindowHost::of(fixture.ctx()).inject_click(ViewportId::ROOT, at, PointerButton::Primary, 1, Default::default(), false);
    fixture.run_injected().settle();
}

pub fn key(fixture: &mut Fixture, key: Key) {
    fixture.key(key, Modifiers::NONE).settle();
}

/// The name of the focused control.
pub fn focused(fixture: &Fixture) -> String {
    let tree = fixture.tree();
    tree.name_of(craft_ui::testing::access::focused_key(tree)).unwrap_or_default().to_owned()
}

/// What was announced since the last call.
pub fn said(fixture: &Fixture) -> Vec<String> {
    let said = craft_ui::runtime::frame::take_output(fixture.ctx()).announcements;
    said.into_iter().map(|text| text.trim_end_matches('\u{200b}').to_owned()).collect()
}

/// Which screens an [`AccountRig`] shows.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Shows {
    Page(Installation),
    Row,
    TwoRows,
}

/// The account screens over an account the trial changes.
pub struct AccountRig {
    pub fixture: Fixture,
    pub account: Rc<RefCell<Account>>,
    actions: Rc<RefCell<Vec<AccountAction>>>,
    pub focus_lost: Rc<Cell<bool>>,
    /// Refresh starts a reading that lasts until the trial sets the account.
    pub reads: Rc<Cell<bool>>,
    pub notices: Rc<RefCell<AccountNotices>>,
}

impl AccountRig {
    pub fn new(shows: Shows, account: Account) -> Self {
        let account = Rc::new(RefCell::new(account));
        let actions = Rc::new(RefCell::new(Vec::new()));
        let focus_lost = Rc::new(Cell::new(false));
        let notices = Rc::new(RefCell::new(AccountNotices::new()));
        let reads = Rc::new(Cell::new(true));
        let (given, seen, lost, reading) = (account.clone(), actions.clone(), focus_lost.clone(), reads.clone());
        let kept = notices.clone();
        let mut fixture = Fixture::new(move |ui| {
            let mut account = given.borrow_mut();
            let mut notices = kept.borrow_mut();
            let mut asked = Vec::new();
            if let Shows::Page(installation) = shows {
                asked.extend(AccountPage::new(APP, &account, installation, &mut notices).show(ui));
            } else {
                for panel in 0..if shows == Shows::TwoRows { 2 } else { 1 } {
                    ui.push_id(panel, |ui| {
                        let out = AccountRow::new(APP, &account, &mut notices).show(ui);
                        asked.extend(out.action);
                        lost.set(lost.get() | out.focus_lost);
                    });
                }
            }
            if let Account::SignedIn(signed_in) = &mut *account
                && asked.contains(&AccountAction::Refresh)
            {
                signed_in.refreshing |= reading.get();
            }
            seen.borrow_mut().extend(asked);
        });
        fixture.room(vec2(520.0, 700.0)).settle();
        AccountRig { fixture, account, actions, focus_lost, reads, notices }
    }

    pub fn set(&mut self, account: Account) {
        *self.account.borrow_mut() = account;
        self.fixture.idle(3).settle();
    }

    /// What was asked for since the last call.
    pub fn asked(&self) -> Vec<AccountAction> {
        std::mem::take(&mut self.actions.borrow_mut())
    }
}

/// Whether a button is plain text in an app whose dialogs show Cancel that way.
pub fn quiet_look_has_plain_text(fixture: &mut Fixture) -> bool {
    fixture.root_value(DialogButtonLook::Quiet).settle();
    fixture.styles_of(std::any::type_name::<Button<'static>>()).iter().any(|style| style.variant == Variant::GHOST)
}

/// The name of the button that opens the dialog of a [`DialogRig`].
pub const OPENER: &str = "Open the dialog";

/// A dialog in its host, opened with the keyboard from the button named [`OPENER`].
pub struct DialogRig {
    pub fixture: Fixture,
    pub host: Rc<RefCell<DialogHost>>,
}

impl DialogRig {
    pub fn open<D: StackDialog>(dialog: D) -> Self {
        Self::open_with(dialog, WordRows::new())
    }

    /// Opens the dialog in a language that has `rows`.
    pub fn open_with<D: StackDialog>(dialog: D, rows: WordRows) -> Self {
        let host = Rc::new(RefCell::new(DialogHost::new()));
        let waiting = RefCell::new(Some(dialog));
        let shown = host.clone();
        let mut fixture = Fixture::new(move |ui| {
            let pressed = Button::new(OPENER).id_salt("opener").show(ui).clicked();
            let mut host = shown.borrow_mut();
            if let Some(dialog) = pressed.then(|| waiting.borrow_mut().take()).flatten() {
                host.open(dialog);
            }
            with_env(ui, |overrides| overrides.words = Some(WordsOverride::Overlay(rows.clone())), |ui| host.run(ui));
        });
        fixture.room(vec2(900.0, 700.0)).frame(vec![Event::WindowFocused(true)]);
        fixture.settle();
        press_by_keyboard(&mut fixture, OPENER);
        DialogRig { fixture, host }
    }

    /// Lets the wait of a button that takes no press at first run out.
    pub fn wait(&mut self) {
        self.fixture.advance(1.0).idle(1).settle();
    }

    /// Changes the open dialog, as the app does between passes.
    #[track_caller]
    pub fn with<D: StackDialog, R>(&mut self, change: impl FnOnce(&mut D) -> R) -> R {
        let out = change(self.host.borrow_mut().get_mut::<D>().expect("the dialog is open"));
        self.fixture.idle(2).settle();
        out
    }

    pub fn answer<D: StackDialog>(&mut self) -> Option<DialogResult<D::Result>> {
        self.host.borrow_mut().take::<D>()
    }

    pub fn is_open<D: StackDialog>(&self) -> bool {
        self.host.borrow().is_open::<D>()
    }
}
