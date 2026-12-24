//! The account row: whose account, its credits, Refresh and Buy Credits on Website, with the account's notice under it.

use craft_ui::buttons::Button;
use craft_ui::contract::{Props as _, Show as _, ShowContainer as _, clicked};
use craft_ui::display::{Shade, Text};
use craft_ui::layout_components::{Row, Stack};
use craft_ui::runtime::env::Env;
use craft_ui::runtime::focus::{FocusRequest, focus_in_run};
use craft_ui::style::TypeRole;
use egui::Ui;

use crate::account::{Account, AccountAction, Balance, SignedIn, WebPage, credits_text};
use crate::by_person;
use crate::notices::{AccountNotices, Kind};
use crate::words::ArtCraftWords;

/// What an [`AccountRow`] reports.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct AccountRowOutput {
    /// What the person asked for this pass. A press an automation client injected is not reported.
    pub action: Option<AccountAction>,
    /// The control that had the focus is gone, with its notice or with the account, and the row has no Refresh to move
    /// it to: move the focus to the control that signs in.
    pub focus_lost: bool,
}

/// The account a panel uses: its name, its credits with Refresh, and Buy Credits on Website, which names the account
/// the website must be signed in to. The account's notice stands under it, one at a time: the password storage is
/// locked, the sign-in ended, the balance is not known, or the sign-in came from another app. Signed out, only the
/// notice shows, and nothing when there is none: the panel says what signing in is for.
///
/// - A notice waits while the person drags, takes no focus, and is announced once, politely.
/// - A notice or an account that goes away with the focus gives it to Refresh.
/// - The end of a reading the person asked for with Refresh is announced, a failed one too; any other change of the
///   balance is not.
#[must_use = "show the row with `show`"]
#[derive(craft_ui::contract::Pattern)]
pub struct AccountRow<'a> {
    app: &'a str,
    account: &'a Account,
    notices: &'a mut AccountNotices,
}

impl<'a> AccountRow<'a> {
    /// The row of `account` in the app named `app`. `notices` is the app's one [`AccountNotices`].
    pub fn new(app: &'a str, account: &'a Account, notices: &'a mut AccountNotices) -> Self {
        AccountRow { app, account, notices }
    }

    /// Shows the row.
    pub fn show(self, ui: &mut Ui) -> AccountRowOutput {
        let AccountRow { app, account, notices } = self;
        let step = notices.settle(ui, app, account);
        let mut action = None;
        let ctx = ui.ctx().clone();
        let (_, focused) = focus_in_run(&ctx, || {
            Stack::new().show(ui, |ui, _| {
                if let Some(signed_in) = account.signed_in() {
                    action = action.or(balance_row(ui, signed_in, Some(&signed_in.name.short()), step.focus_lost));
                    action = action.or(buy(ui, app, signed_in));
                }
                action = action.or(notices.show(ui, app, account, &step));
            })
        });
        let action = action.filter(|_| by_person(&ctx));
        notices.asked_for(ui, account, action, focused.is_some());
        // Refresh or the locked storage's notice takes the focus where the row shows one.
        let taken = account.signed_in().is_some() || step.kind == Some(Kind::Locked);
        AccountRowOutput { action, focus_lost: step.focus_lost && !taken }
    }
}

/// The credits of `signed_in` and Refresh, after the account's `name` where the row says it. Refresh takes the focus
/// with `take_focus`.
pub(crate) fn balance_row(ui: &mut Ui, signed_in: &SignedIn, name: Option<&str>, take_focus: bool) -> Option<AccountAction> {
    let env = Env::of(ui);
    let words = env.words::<ArtCraftWords>();
    let mut pressed = false;
    Row::new().wrap(true).id_salt("balance").show(ui, |ui, _| {
        if let Some(name) = name {
            Text::new(name.to_owned()).role(TypeRole::BodyStrong).show(ui);
        }
        match signed_in.balance {
            Balance::Known(credits) => Text::new(credits_text(&env, &words, credits)).show(ui),
            Balance::Loading => Text::new(words.credits_loading.clone()).shade(Shade::Muted).show(ui),
            Balance::Unknown(_) => Text::new(words.credits_unknown.clone()).shade(Shade::Muted).show(ui),
        };
        let mut refresh = Button::new(words.refresh.clone()).tooltip(words.refresh_tip.clone()).id_salt("refresh");
        if take_focus {
            refresh = refresh.request_focus(FocusRequest::Take);
        }
        pressed |= clicked(&refresh.show(ui));
    });
    pressed.then_some(AccountAction::Refresh)
}

/// Buy Credits on Website, right under the line that names the account the website must be signed in to.
pub(crate) fn buy(ui: &mut Ui, app: &str, signed_in: &SignedIn) -> Option<AccountAction> {
    let words = Env::of(ui).words::<ArtCraftWords>();
    let name = signed_in.name.short();
    Text::new(words.check_website.fill(&[("name", &name)])).shade(Shade::Muted).show(ui);
    let tip = words.buy_tip.fill(&[("app", app), ("name", &name)]);
    let out = Button::new(words.buy.clone()).tooltip(tip).id_salt("buy").show(ui);
    clicked(&out).then_some(AccountAction::Open(WebPage::BuyCredits))
}
