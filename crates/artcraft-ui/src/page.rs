//! The ArtCraft Account page of an app's Preferences.

use craft_theme::variant::Variant;
use craft_ui::buttons::{Button, Link};
use craft_ui::contract::{Props as _, Show as _, ShowContainer as _, clicked};
use craft_ui::display::{Shade, Text};
use craft_ui::layout_components::{Row, Stack};
use craft_ui::runtime::env::{Env, Label};
use craft_ui::runtime::focus::{FocusRequest, focus_in_run};
use egui::Ui;

use crate::account::{Account, AccountAction, Installation, SignedIn, WebPage};
use crate::by_person;
use crate::notices::{AccountNotices, Kind};
use crate::row::{balance_row, buy};
use crate::words::ArtCraftWords;

/// The account page of an app's Preferences: signed in, the account with Sign Out, its credits with Refresh, the
/// website's buttons and who shares the sign-in; signed out, what an account is for and Sign In with Browser. The
/// account's notice stands under the credits as in an [`AccountRow`](crate::AccountRow). In the web build the page
/// only leads to the desktop app.
///
/// The page's title ([`ArtCraftWords::page_title`]) is the Preferences window's to show. Its dialogs open as children
/// of that window (`DialogHost::open_child`). When signing in or out takes away the button that had the focus, Refresh
/// or Sign In with Browser takes it.
#[must_use = "show the page with `show`"]
#[derive(craft_ui::contract::Pattern)]
pub struct AccountPage<'a> {
    app: &'a str,
    account: &'a Account,
    installation: Installation,
    notices: &'a mut AccountNotices,
}

impl<'a> AccountPage<'a> {
    /// The page of `account` in the app named `app`, whose sign-in `installation` shares. `notices` is the app's one
    /// [`AccountNotices`].
    pub fn new(app: &'a str, account: &'a Account, installation: Installation, notices: &'a mut AccountNotices) -> Self {
        AccountPage { app, account, installation, notices }
    }

    /// Shows the page and reports what the person asked for. A press an automation client injected is not reported.
    pub fn show(self, ui: &mut Ui) -> Option<AccountAction> {
        let AccountPage { app, account, installation, notices } = self;
        let words = Env::of(ui).words::<ArtCraftWords>();
        let mut action = None;
        if installation == Installation::Web {
            Stack::new().show(ui, |ui, _| {
                Text::new(words.web_only.clone()).show(ui);
                action = action.or(page_link(ui, &words, words.get_desktop.clone(), WebPage::DesktopApp));
            });
            return action.filter(|_| by_person(ui.ctx()));
        }
        let step = notices.settle(ui, app, account);
        let ctx = ui.ctx().clone();
        let (_, focused) = focus_in_run(&ctx, || {
            Stack::new().show(ui, |ui, _| {
                match account.signed_in() {
                    Some(signed_in) => {
                        action = action.or(identity(ui, &words, signed_in));
                        action = action.or(balance_row(ui, signed_in, None, step.focus_lost));
                        action = action.or(notices.show(ui, app, account, &step));
                        action = action.or(buy(ui, app, signed_in));
                        action = action.or(website(ui, &words));
                        Text::new(words.on_website.clone()).show(ui);
                        Text::new(shared_by(&words, app, installation)).show(ui);
                    }
                    None => {
                        action = action.or(notices.show(ui, app, account, &step));
                        // The locked storage's message stands in place of the invitation: somebody is signed in.
                        if step.kind != Some(Kind::Locked) {
                            action = action.or(invitation(ui, &words, step.focus_lost));
                        }
                    }
                }
                Text::new(words.page_note.clone()).shade(Shade::Muted).show(ui);
                let agents = Link::new(words.agents_link.clone()).in_sentence(words.agents_before.clone(), words.agents_after.clone()).show(ui);
                action = action.or(clicked(&agents).then_some(AccountAction::AiIntegrations));
            })
        });
        let action = action.filter(|_| by_person(&ctx));
        notices.asked_for(ui, account, action, focused.is_some());
        action
    }
}

/// Whose account it is, with Sign Out.
fn identity(ui: &mut Ui, words: &ArtCraftWords, signed_in: &SignedIn) -> Option<AccountAction> {
    let mut pressed = false;
    Row::new().wrap(true).id_salt("identity").show(ui, |ui, _| {
        Text::new(words.signed_in_as.fill(&[("name", &signed_in.name.short())])).show(ui);
        pressed |= clicked(&Button::new(words.sign_out_open.clone()).id_salt("sign out").show(ui));
    });
    pressed.then_some(AccountAction::SignOut)
}

/// The website's own buttons.
fn website(ui: &mut Ui, words: &ArtCraftWords) -> Option<AccountAction> {
    let mut action = None;
    Row::new().wrap(true).id_salt("website").show(ui, |ui, _| {
        action = action.or(page_link(ui, words, words.website.clone(), WebPage::Website));
        action = action.or(page_link(ui, words, words.help.clone(), WebPage::Help));
    });
    action
}

/// What signing in is for. Sign In takes the focus with `take_focus`.
fn invitation(ui: &mut Ui, words: &ArtCraftWords, take_focus: bool) -> Option<AccountAction> {
    Text::new(words.invite.clone()).show(ui);
    let mut sign_in = Button::new(words.sign_in.clone()).variant(Variant::PRIMARY).id_salt("sign in");
    if take_focus {
        sign_in = sign_in.request_focus(FocusRequest::Take);
    }
    let mut action = clicked(&sign_in.show(ui)).then_some(AccountAction::SignIn);
    Row::new().wrap(true).id_salt("links").show(ui, |ui, _| {
        action = action.or(page_link(ui, words, words.create_account.clone(), WebPage::CreateAccount));
        action = action.or(page_link(ui, words, words.help.clone(), WebPage::Help));
    });
    action
}

/// A button that opens `page` in the browser, and says so.
fn page_link(ui: &mut Ui, words: &ArtCraftWords, label: Label, page: WebPage) -> Option<AccountAction> {
    let out = Button::new(label).tooltip(words.opens_browser.clone()).show(ui);
    clicked(&out).then_some(AccountAction::Open(page))
}

/// Which apps use the sign-in.
fn shared_by(words: &ArtCraftWords, app: &str, installation: Installation) -> String {
    match installation {
        Installation::ThisCopy => words.shared_copy.fill(&[("app", app)]),
        Installation::PortableFolder => words.shared_folder.as_str().to_owned(),
        Installation::Shared | Installation::Web => words.shared.as_str().to_owned(),
    }
}
