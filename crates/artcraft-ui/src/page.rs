//! The ArtCraft Account page of an app's Preferences.

use std::fmt::Debug;
use std::hash::Hash;

use craft_behavior::IconId;
use craft_i18n::base_direction;
use craft_theme::ControlSize;
use craft_theme::variant::{Tone, Variant};
use craft_ui::buttons::{Button, IconButtonShape, Link};
use craft_ui::contract::{Gap, Props as _, RowAlign, Show as _, ShowContainer as _, clicked};
use craft_ui::display::{Divider, Elide, Icon, Shade, Text};
use craft_ui::layout_components::{Row, Stack};
use craft_ui::notices::{Notice, NoticeIcon, NoticeLayout};
use craft_ui::primitives::IconSpec;
use craft_ui::runtime::env::{Env, Label};
use craft_ui::runtime::focus::{FocusRequest, focus_in_run};
use craft_ui::style::{Ink, Span, TypeRole};
use egui::Ui;

use crate::account::{Account, AccountAction, Installation, SignedIn, WebPage, in_own_direction};
use crate::by_person;
use crate::look::plate;
use crate::notices::{AccountNotices, FocusIn, Kind, NoticePress};
use crate::row::{buy, check_website, credits_line, page_role};
use crate::words::ArtCraftWords;

/// The account page of an app's Preferences: signed in, the account with Sign Out, its credits with Refresh, the
/// website's links and who shares the sign-in; signed out, what an account is for and Sign In with Browser. The
/// account's notice stands under its name. In the web build the page only leads to the desktop app.
///
/// The page's title ([`ArtCraftWords::page_title`]) is the Preferences window's to show. Its dialogs open as children
/// of that window (`DialogHost::open_child`). When signing in or out takes away the button that had the focus, Refresh,
/// the notice in its place or Sign In with Browser takes it. The credits give way to the notice that says the balance is
/// not known, and the notice of a sign-in that ended leaves signing in to the page's button.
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
        let step = notices.settle(ui, app, account, None);
        let ctx = ui.ctx().clone();
        let mut credits_focused = false;
        let (_, focused) = focus_in_run(&ctx, || {
            Stack::new().fill_width().gap(Gap::Section).show(ui, |ui, _| {
                match account.signed_in() {
                    Some(signed_in) => {
                        action = action.or(identity(ui, &words, signed_in));
                        action = action.or(notices.show(ui, app, account, &step, false).and_then(NoticePress::account));
                        plate(ui, step.credits, |ui| {
                            let look = (page_role(ui, signed_in), IconButtonShape::Square);
                            Row::new().fill_width().wrap(true).align(RowAlign::SpaceBetween).id_salt("balance").show(ui, |ui, _| {
                                action = action.or(credits_line(ui, signed_in, &step, look, &mut credits_focused));
                                action = action.or(buy(ui, app, signed_in));
                            });
                        });
                        action = action.or(website(ui, &words, signed_in));
                    }
                    None => {
                        action = action.or(notices.show(ui, app, account, &step, true).and_then(NoticePress::account));
                        // The locked storage's message stands in place of the invitation: somebody is signed in.
                        if step.kind != Some(Kind::Locked) {
                            action = action.or(invitation(ui, &words, step.focus_lost));
                        }
                    }
                }
                Divider::horizontal().show(ui);
                Stack::new().id_salt("notes").show(ui, |ui, _| {
                    if account.signed_in().is_some() {
                        note(ui, shared_by(&words, app, installation));
                    }
                    note(ui, words.page_note.clone());
                    let agents = Link::new(words.agents_link.clone())
                        .role(TypeRole::Label)
                        .in_sentence(words.agents_before.clone(), words.agents_after.clone())
                        .muted_sentence()
                        .keep_together()
                        .show(ui);
                    action = action.or(clicked(&agents).then_some(AccountAction::AiIntegrations));
                });
            })
        });
        let action = action.filter(|_| by_person(&ctx));
        notices.asked_for(ui, account, action, FocusIn { panel: focused.is_some(), credits: credits_focused });
        action
    }
}

/// Whose account it is, with Sign Out at the end edge.
fn identity(ui: &mut Ui, words: &ArtCraftWords, signed_in: &SignedIn) -> Option<AccountAction> {
    let mut pressed = false;
    Row::new().fill_width().wrap(true).align(RowAlign::SpaceBetween).id_salt("identity").show(ui, |ui, _| {
        let name = signed_in.name.as_str();
        let line = words.signed_in_as.fill(&[("name", name)]);
        let drawn = in_own_direction(&Env::of(ui), line.clone());
        Text::styled(strong_name(drawn, name)).label(line).elide(Elide::End).show(ui);
        pressed |= clicked(&Button::new(words.sign_out_open.clone()).id_salt("sign out").show(ui));
    });
    pressed.then_some(AccountAction::SignOut)
}

/// `line` with the account's `name` in it strong.
fn strong_name(line: String, name: &str) -> Vec<Span<'static>> {
    match line.split_once(name) {
        Some((before, after)) => {
            let parts = [Span::new(before.to_owned()), Span::new(name.to_owned()).strong(), Span::new(after.to_owned())];
            parts.into_iter().filter(|span| !span.text.is_empty()).collect()
        }
        None => vec![Span::new(line)],
    }
}

/// What the website is for and which account it must be signed in to, with its links.
fn website(ui: &mut Ui, words: &ArtCraftWords, signed_in: &SignedIn) -> Option<AccountAction> {
    let mut action = None;
    Stack::new().id_salt("website").show(ui, |ui, _| {
        let env = Env::of(ui);
        let (about, check) = (words.on_website.as_str(), check_website(words, signed_in));
        // One of the two can be in another language, when only the other is translated. Each then has its own direction.
        let line = format!("{about} {check}");
        let drawn = if base_direction(about) == base_direction(&check) {
            in_own_direction(&env, line.clone())
        } else {
            format!("{} {}", in_own_direction(&env, about.to_owned()), in_own_direction(&env, check))
        };
        Text::styled(vec![Span::new(drawn)]).label(line).role(TypeRole::Label).shade(Shade::Muted).show(ui);
        Row::new().wrap(true).gap(Gap::Section).id_salt("links").show(ui, |ui, _| {
            action = action.or(page_link(ui, words, words.website.clone(), WebPage::Website));
            action = action.or(page_link(ui, words, words.help.clone(), WebPage::Help));
        });
    });
    action
}

/// What signing in is for, in the middle of the page. Sign In takes the focus with `take_focus`.
fn invitation(ui: &mut Ui, words: &ArtCraftWords, take_focus: bool) -> Option<AccountAction> {
    let globe = NoticeIcon::Custom(IconSpec::svg(IconId::new("globe")));
    Notice::new(Tone::Neutral, Label::Empty).layout(NoticeLayout::Centred).icon(globe).title(words.invite.clone()).show(ui);
    let mut action = None;
    Row::new().fill_width().align(RowAlign::Center).id_salt("invitation").show(ui, |ui, _| {
        let mut sign_in = Button::new(words.sign_in.clone()).variant(Variant::PRIMARY).id_salt("sign in");
        if take_focus {
            sign_in = sign_in.request_focus(FocusRequest::Take);
        }
        action = action.or(clicked(&sign_in.show(ui)).then_some(AccountAction::SignIn));
    });
    Row::new().fill_width().wrap(true).align(RowAlign::Center).gap(Gap::Section).id_salt("links").show(ui, |ui, _| {
        action = action.or(page_link(ui, words, words.create_account.clone(), WebPage::CreateAccount));
        action = action.or(page_link(ui, words, words.help.clone(), WebPage::Help));
    });
    action
}

/// A link that opens `page` in the browser, and says so.
pub(crate) fn page_link(ui: &mut Ui, words: &ArtCraftWords, label: Label, page: WebPage) -> Option<AccountAction> {
    browser_link(ui, page, label, TypeRole::Body, &words.opens_browser).then_some(AccountAction::Open(page))
}

/// A link that opens something in the browser, with the icon and the tooltip that say so, and whether it was pressed. It
/// keeps the focus under its `key` when the language changes the label.
pub(crate) fn browser_link(ui: &mut Ui, key: impl Hash + Debug, label: Label, role: TypeRole, tooltip: &Label) -> bool {
    let mut pressed = false;
    Row::new().gap(Gap::Tight).id_salt(key).show(ui, |ui, _| {
        pressed |= clicked(&Link::new(label.clone()).role(role).tooltip(tooltip.clone()).id_salt("link").show(ui));
        Icon::new(IconSpec::svg(IconId::new("open")).ink(Ink::Muted)).size(ControlSize::Sm).show(ui);
    });
    pressed
}

/// A line of supporting text.
fn note(ui: &mut Ui, text: impl Into<Label>) {
    Text::new(text).role(TypeRole::Label).shade(Shade::Muted).show(ui);
}

/// Which apps use the sign-in.
fn shared_by(words: &ArtCraftWords, app: &str, installation: Installation) -> String {
    match installation {
        Installation::ThisCopy => words.shared_copy.fill(&[("app", app)]),
        Installation::PortableFolder => words.shared_folder.as_str().to_owned(),
        Installation::Shared | Installation::Web => words.shared.as_str().to_owned(),
    }
}
