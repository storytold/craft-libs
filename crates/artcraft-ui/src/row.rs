//! The account row: whose account, its credits and Refresh, the account's notice, and Buy Credits on Website.

use craft_behavior::IconId;
use craft_ui::buttons::{Button, IconButton};
use craft_ui::contract::{Gap, Props as _, RowAlign, Show as _, ShowContainer as _, clicked};
use craft_ui::display::{Elide, Shade, Text};
use craft_ui::layout_components::{Row, Stack};
use craft_ui::runtime::env::Env;
use craft_ui::runtime::focus::{FocusRequest, focus_in_run};
use craft_ui::style::TypeRole;
use egui::Ui;

use crate::account::{Account, AccountAction, Balance, SignedIn, WebPage, credits_text, one_ending};
use crate::by_person;
use crate::notices::{AccountNotices, FocusIn, Kind, Step};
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
/// - The credits give way to the notice that says the balance is not known, which has the one Refresh, until a reading
///   succeeds. While the app reads, Refresh keeps its place and takes no press: a spinner stands for its icon, and in
///   the notice the button says that the credits are being checked.
/// - A notice or an account that goes away with the focus gives it to Refresh, or to the notice in Refresh's place.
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
        let mut credits_focused = false;
        let (_, focused) = focus_in_run(&ctx, || {
            Stack::new().fill_width().gap(Gap::Section).show(ui, |ui, _| {
                if let Some(signed_in) = account.signed_in() {
                    Stack::new().fill_width().gap(Gap::Stack).id_salt("account").show(ui, |ui, _| {
                        action = action.or(balance_row(ui, signed_in, &step, &mut credits_focused));
                        action = action.or(buy(ui, app, signed_in));
                    });
                }
                action = action.or(notices.show(ui, app, account, &step, false));
            })
        });
        let action = action.filter(|_| by_person(&ctx));
        notices.asked_for(ui, account, action, FocusIn { panel: focused.is_some(), credits: credits_focused });
        // Refresh, or the notice that stands in its place, takes the focus where the row shows one.
        let taken = account.signed_in().is_some() || step.kind == Some(Kind::Locked);
        AccountRowOutput { action, focus_lost: step.focus_lost && !taken }
    }
}

/// Whose account it is, with the credits line of `step` at the end edge.
fn balance_row(ui: &mut Ui, signed_in: &SignedIn, step: &Step, focused: &mut bool) -> Option<AccountAction> {
    let mut action = None;
    Row::new().fill_width().wrap(true).align(RowAlign::SpaceBetween).id_salt("balance").show(ui, |ui, _| {
        Text::new(signed_in.name.short()).role(TypeRole::BodyStrong).elide(Elide::End).show(ui);
        action = action.or(credits_line(ui, signed_in, step, TypeRole::Body, focused));
    });
    action
}

/// The credits with Refresh beside them, where `step` shows them: a balance that is known stands in `role`. Refresh
/// takes the focus the step lost, and `focused` tells whether it has the focus.
pub(crate) fn credits_line(ui: &mut Ui, signed_in: &SignedIn, step: &Step, role: TypeRole, focused: &mut bool) -> Option<AccountAction> {
    if !step.credits {
        return None;
    }
    let ctx = ui.ctx().clone();
    let mut pressed = false;
    let (_, focus) = focus_in_run(&ctx, || {
        Row::new().id_salt("credits").show(ui, |ui, _| {
            credits(ui, signed_in, role);
            pressed |= refresh(ui, step.focus_lost, signed_in.reading());
        })
    });
    *focused |= focus.is_some();
    pressed.then_some(AccountAction::Refresh)
}

/// The credits of `signed_in`: a balance that is known in `role`, or where its reading stands.
fn credits(ui: &mut Ui, signed_in: &SignedIn, role: TypeRole) {
    let env = Env::of(ui);
    let words = env.words::<ArtCraftWords>();
    let line = match signed_in.balance {
        Balance::Known(credits) => Text::new(credits_text(&env, &words, credits)).role(role),
        Balance::Loading => Text::new(words.credits_loading.clone()),
        Balance::Unknown(_) if signed_in.refreshing => Text::new(words.credits_loading.clone()),
        Balance::Unknown(_) => Text::new(words.credits_unknown.clone()).shade(Shade::Muted),
    };
    line.show(ui);
}

/// Refresh, as an icon whose tooltip starts with its word. A spinner takes the icon's place while the app is `reading`.
/// It takes the focus with `take_focus`.
fn refresh(ui: &mut Ui, take_focus: bool, reading: bool) -> bool {
    let words = Env::of(ui).words::<ArtCraftWords>();
    let tip = format!("{}\n{}", words.refresh.as_str(), words.refresh_tip.as_str());
    let mut refresh = IconButton::new(IconId::new("refresh")).label(words.refresh.clone()).loading(reading).tooltip(tip).id_salt("refresh");
    if take_focus {
        refresh = refresh.request_focus(FocusRequest::Take);
    }
    clicked(&refresh.show(ui))
}

/// Buy Credits on Website, right under the line that names the account the website must be signed in to.
pub(crate) fn buy(ui: &mut Ui, app: &str, signed_in: &SignedIn) -> Option<AccountAction> {
    let words = Env::of(ui).words::<ArtCraftWords>();
    let name = signed_in.name.short();
    Text::new(one_ending(&words.check_website.fill(&[("name", &name)]))).role(TypeRole::Label).shade(Shade::Muted).show(ui);
    let tip = one_ending(&words.buy_tip.fill(&[("app", app), ("name", &name)]));
    let out = Button::new(words.buy.clone()).tooltip(tip).id_salt("buy").show(ui);
    clicked(&out).then_some(AccountAction::Open(WebPage::BuyCredits))
}
