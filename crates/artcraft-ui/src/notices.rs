//! The notice under the account row: which one is due, what has been said, and what the person dismissed.

use craft_theme::variant::Tone;
use craft_ui::contract::{Props as _, Show as _};
use craft_ui::display::Shade;
use craft_ui::notices::NoticeAction;
use craft_ui::runtime::access::{Politeness, announce};
use craft_ui::runtime::env::{Env, Label, WordRows, WordSet as _, WordsOverride, with_env};
use craft_ui::runtime::focus::{FocusRequest, focus_in_run, has, has_any};
use craft_ui::runtime::frame::{clock, request_repaint, request_repaint_after};
use craft_ui::runtime::measure;
use craft_ui::runtime::overlay::covered_by_modal;
use craft_ui::style::TypeRole;
use egui::{Id, Ui};

use crate::account::{
    Account, AccountAction, AccountName, Balance, SignedIn, SignedOut, WebPage, credits_text, last_balance_text, one_ending, text_in_own_direction,
};
use crate::generate::{CreditNews, CreditNewsKind, PanelMemory, Reach};
use crate::look::{card, with_flat_cards};
use crate::words::ArtCraftWords;

/// The notices, the most pressing first: one shows at a time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    Locked,
    NotAccepted,
    Ended,
    Offline,
    NotResponding,
    BalanceUnknown,
    NotEnough,
    Used,
    Low,
    OtherApp,
}

/// What a panel that makes pictures knows beside the account.
#[derive(Clone, Copy, Debug)]
pub(crate) struct News {
    pub(crate) credit: Option<CreditNews>,
    pub(crate) reach: Reach,
    /// The price of a picture is known. Without it, nobody can say for how many pictures the credits are enough.
    pub(crate) priced: bool,
}

/// What the person pressed in a notice.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum NoticePress {
    Account(AccountAction),
    /// Try to reach ArtCraft again.
    Reconnect,
    /// Close on a credit notice.
    Dismissed(CreditNewsKind),
}

impl NoticePress {
    /// The press as an action of the account.
    pub(crate) const fn account(self) -> Option<AccountAction> {
        match self {
            NoticePress::Account(action) => Some(action),
            NoticePress::Reconnect | NoticePress::Dismissed(_) => None,
        }
    }
}

/// What the person has been told of one notice.
#[derive(Clone, Copy, Debug, Default)]
struct Mark {
    said: bool,
    dismissed: bool,
}

/// Where a reading of the balance that the person asked for stands.
#[derive(Clone, Copy, Debug, Default)]
enum Asked {
    #[default]
    No,
    /// The person pressed Refresh at this time, at this balance, and no reading has been seen yet.
    Pressed { at: f64, balance: Balance },
    /// The app is reading.
    Reading,
}

/// The seconds after a press of Refresh in which a reading must start to count as its answer.
const ANSWERED: f64 = 0.5;

/// The seconds the settings stay the same before the person is told that the credits are not enough for them.
const SETTLED: f64 = 1.0;

/// How many passes later a lost focus still counts as lost from the page or row: the focus leaves a closing dialog in
/// a pass or two.
const SOON: u64 = 3;

/// What the account screens remember between passes: the notice shown, whether it was announced or dismissed, and a
/// Refresh under way. Keep one for the whole app and give it to every [`AccountPage`](crate::AccountPage),
/// [`AccountRow`](crate::AccountRow), [`LibraryPanel`](crate::LibraryPanel) and [`GeneratePanel`](crate::GeneratePanel),
/// so that a notice is announced once however many of them show it.
#[derive(Clone, Debug, Default)]
pub struct AccountNotices {
    marks: [Mark; Kind::ALL.len()],
    /// The notice the last pass showed: on a page or row, and in a panel that has news.
    shown: [Option<Kind>; 2],
    /// Where a control of the notice last had the focus.
    focused: Option<Focused>,
    /// The page or row that last had the focus.
    held: Option<Held>,
    /// The account the marks are about.
    account: Option<AccountName>,
    asked: Asked,
    /// The credit news of the last pass that had any, and since when it has been the same.
    credit: Option<(CreditNews, f64)>,
    /// The notice that the credits are low was shown, and the app has not been told.
    low_shown: bool,
    /// The notice of these finished pictures has said that the credits are low.
    low_told: bool,
    /// The balance that was last said to be low.
    low_balance: Option<u64>,
    /// The news of a finished picture that was announced while a more pressing notice stood in the place of its own.
    said_under: Option<CreditNews>,
    /// What the picture panel remembers.
    pub(crate) panel: PanelMemory,
}

/// The page or row that had the focus, or that a dialog opened from it will give the focus back to.
#[derive(Clone, Debug)]
struct Held {
    owner: Id,
    /// The account it was signed in to.
    name: Option<AccountName>,
    /// The focus was on the Refresh of its credits line.
    on_credits: bool,
    pass: u64,
}

/// Where the focus is in a page or row.
#[derive(Clone, Copy, Debug)]
pub(crate) struct FocusIn {
    /// On one of its controls.
    pub(crate) panel: bool,
    /// On the Refresh of its credits line.
    pub(crate) credits: bool,
}

/// What a pass tells the notices beside the account.
#[derive(Clone, Copy, Debug)]
struct Pass {
    /// The page or row that asks.
    owner: Id,
    /// The pass's number in its window; each window counts its own.
    number: u64,
    /// The time in seconds, the same in every window.
    now: f64,
    /// The person holds a pointer button.
    dragging: bool,
    /// A dialog stands over the page or row.
    covered: bool,
    /// Something in the window has the focus.
    focused: bool,
    /// The notice that last had the focus still has it.
    in_notice: bool,
}

/// The notice that had the focus.
#[derive(Clone, Copy, Debug)]
struct Focused {
    /// The page or row that showed it.
    owner: Id,
    kind: Kind,
    /// The notice's id.
    id: Id,
    pass: u64,
}

/// What a pass shows.
#[derive(Clone, Debug)]
pub(crate) struct Step {
    /// The page or row the step is for.
    pub(crate) owner: Id,
    /// The notice due.
    pub(crate) kind: Option<Kind>,
    /// What the panel knows beside the account.
    news: Option<News>,
    /// The credits line shows. It gives way to the notice that says the balance is not known, which has a Refresh of its
    /// own, until a reading succeeds.
    pub(crate) credits: bool,
    /// The control of `owner` that had the focus is gone, with its notice or with the account: the focus belongs on the
    /// control that stands now.
    pub(crate) focus_lost: bool,
    /// The notice is new to the person.
    say: bool,
    /// A picture is ready, which the notice does not tell.
    say_ready: bool,
    /// The balance the person asked for has arrived.
    read: Option<u64>,
}

impl Step {
    /// The notice says that ArtCraft cannot be reached, so the credits line shows the last known balance.
    pub(crate) const fn out_of_reach(&self) -> bool {
        matches!(self.kind, Some(Kind::Offline | Kind::NotResponding))
    }

    /// The notice has a Buy Credits on Website of its own.
    pub(crate) fn sells(&self) -> bool {
        self.kind.is_some_and(|kind| actions(kind, self.news).contains(&BUY))
    }
}

const BUY: NoticePress = NoticePress::Account(AccountAction::Open(WebPage::BuyCredits));

impl Kind {
    /// Whether `account` and `news` call for the notice.
    fn applies(self, account: &Account, news: Option<News>) -> bool {
        let signed_in = account.signed_in();
        match self {
            Kind::Locked => matches!(account, Account::Locked(_)),
            Kind::NotAccepted => *account == Account::SignedOut(SignedOut::NotAccepted),
            Kind::Ended => *account == Account::SignedOut(SignedOut::Ended),
            Kind::BalanceUnknown => signed_in.is_some_and(|signed_in| matches!(signed_in.balance, Balance::Unknown(_))),
            Kind::OtherApp => signed_in.is_some_and(|signed_in| signed_in.from_other_app),
            Kind::Offline | Kind::NotResponding | Kind::NotEnough | Kind::Used | Kind::Low => {
                signed_in.is_some() && news.is_some_and(|news| self.is_in(news))
            }
        }
    }

    /// Whether `news` holds what the notice tells. A notice about the account is in none.
    fn is_in(self, news: News) -> bool {
        match self {
            Kind::Offline => news.reach == Reach::Offline,
            Kind::NotResponding => news.reach == Reach::NotResponding,
            Kind::NotEnough => matches!(news.credit, Some(CreditNews::NotEnough { .. })),
            Kind::Used => matches!(news.credit, Some(CreditNews::Used { .. })),
            Kind::Low => matches!(news.credit, Some(CreditNews::Low { .. })),
            Kind::Locked | Kind::NotAccepted | Kind::Ended | Kind::BalanceUnknown | Kind::OtherApp => false,
        }
    }

    /// Whether what the notice was about is over with `account` and `news`, so that the next time is news again.
    fn is_over(self, account: &Account, news: Option<News>) -> bool {
        match self {
            Kind::Locked => !matches!(account, Account::Locked(_)),
            Kind::NotAccepted | Kind::Ended => account.signed_in().is_some(),
            // A reading that is running or has failed again settles nothing.
            Kind::BalanceUnknown => match account {
                Account::SignedOut(_) => true,
                Account::SignedIn(signed_in) => matches!(signed_in.balance, Balance::Known(_)),
                Account::Locked(_) => false,
            },
            Kind::OtherApp => account.signed_in().is_none_or(|signed_in| !signed_in.from_other_app),
            // A page or row does not have the news, so it cannot tell.
            Kind::Offline | Kind::NotResponding | Kind::NotEnough | Kind::Used => news.is_some_and(|news| !self.is_in(news)),
            // The news goes away while the app asks for the price, and that settles nothing.
            Kind::Low => {
                let enough = |news: News| !self.is_in(news) && (news.priced || news.credit.is_some());
                matches!(account, Account::SignedOut(_)) || news.is_some_and(enough)
            }
        }
    }

    /// The credit news the notice tells.
    const fn credit(self) -> Option<CreditNewsKind> {
        match self {
            Kind::NotEnough => Some(CreditNewsKind::NotEnough),
            Kind::Used => Some(CreditNewsKind::Used),
            Kind::Low => Some(CreditNewsKind::Low),
            _ => None,
        }
    }

    /// The notice describes a state that keeps the person from going on, so it stays while that lasts.
    const fn stays(self) -> bool {
        matches!(self, Kind::Offline | Kind::NotResponding | Kind::BalanceUnknown | Kind::NotEnough)
    }

    const ALL: [Kind; 10] = [
        Kind::Locked,
        Kind::NotAccepted,
        Kind::Ended,
        Kind::Offline,
        Kind::NotResponding,
        Kind::BalanceUnknown,
        Kind::NotEnough,
        Kind::Used,
        Kind::Low,
        Kind::OtherApp,
    ];
}

/// Whether `now` tells of pictures that `before` did not. A balance that became known later, or that grew because the
/// person bought credits, is the same news.
fn more_pictures(before: CreditNews, now: CreditNews) -> bool {
    let (CreditNews::Used { pictures: had, credits: spent, left: before_left, .. }, CreditNews::Used { pictures, credits, left, .. }) = (before, now)
    else {
        return false;
    };
    (had, spent) != (pictures, credits) || matches!((before_left, left), (Some(before), Some(now)) if now < before)
}

/// Whether the balance grew from `before` to `now`.
fn bought(before: CreditNews, now: CreditNews) -> bool {
    matches!((before, now), (CreditNews::Used { left: Some(before), .. }, CreditNews::Used { left: Some(now), .. }) if now > before)
}

/// Whether the notice of a finished picture says in `now`, and not in `before`, that the credits are low.
const fn now_low(before: CreditNews, now: CreditNews) -> bool {
    matches!((before, now), (CreditNews::Used { low: None, .. }, CreditNews::Used { low: Some(_), .. }))
}

impl AccountNotices {
    /// Nothing shown or said yet.
    pub fn new() -> Self {
        AccountNotices::default()
    }

    /// Settles what this pass shows for `account` and announces what is new. `news` is what a panel that makes pictures
    /// knows beside the account; a page or row has none. A measuring run changes and announces nothing.
    pub(crate) fn settle(&mut self, ui: &Ui, app: &str, account: &Account, news: Option<News>) -> Step {
        let ctx = ui.ctx();
        let pass = Pass {
            owner: ui.scope_id(),
            number: ctx.cumulative_pass_nr(),
            now: clock(ctx),
            dragging: ui.input(|input| input.pointer.any_down()),
            covered: covered_by_modal(ctx),
            focused: has_any(ctx),
            in_notice: self.focused.is_some_and(|focused| has(ctx, focused.id)),
        };
        if measure::active(ctx) {
            return self.clone().advance(pass, account, news);
        }
        let step = self.advance(pass, account, news);
        if let Asked::Pressed { at, .. } = self.asked {
            request_repaint_after(ctx, at + ANSWERED - pass.now);
        }
        if let Some((_, since)) = self.credit.filter(|_| step.kind == Some(Kind::NotEnough) && !self.marks[Kind::NotEnough as usize].said) {
            request_repaint_after(ctx, since + SETTLED - pass.now);
        }
        let env = Env::of(ui);
        let words = env.words::<ArtCraftWords>();
        if let Some(kind) = step.kind.filter(|_| step.say) {
            announce(ctx, message(kind, &env, &words, app, account, news), Politeness::Polite);
        }
        if step.say_ready {
            announce(ctx, message(Kind::Used, &env, &words, app, account, news), Politeness::Polite);
        }
        if let Some(credits) = step.read {
            announce(ctx, credits_text(&env, &words, credits), Politeness::Polite);
        }
        step
    }

    /// Forgets the notices that are over with `account` and `news`, so that the next time is news again. A panel that shows
    /// no notice of a signed-in account calls it in place of [`settle`](Self::settle).
    pub(crate) fn close_over(&mut self, account: &Account, news: Option<News>) {
        for kind in Kind::ALL {
            if kind.is_over(account, news) {
                self.marks[kind as usize] = Mark::default();
            }
        }
        if Kind::Used.is_over(account, news) {
            self.low_told = false;
        }
    }

    fn advance(&mut self, pass: Pass, account: &Account, news: Option<News>) -> Step {
        let owner = pass.owner;
        let name = account.name();
        if name.is_some() && name != self.account.as_ref() {
            self.account = name.cloned();
            for kind in [Kind::Locked, Kind::BalanceUnknown, Kind::NotEnough, Kind::Used, Kind::Low, Kind::OtherApp] {
                self.marks[kind as usize] = Mark::default();
            }
            self.asked = Asked::No;
            (self.low_shown, self.low_told) = (false, false);
            self.said_under = None;
            self.panel = PanelMemory::default();
        }
        self.close_over(account, news);
        if let Some(News { credit, .. }) = news {
            // The balance can have grown while the app asked for a price.
            if let Some(CreditNews::Low { balance, .. }) = credit
                && self.low_balance.replace(balance).is_some_and(|before| balance > before)
            {
                self.marks[Kind::Low as usize] = Mark::default();
            }
            let before = self.credit.map(|(before, _)| before);
            if before != credit {
                if let (Some(before), Some(now)) = (before, credit) {
                    let more = more_pictures(before, now);
                    // How many pictures the credits are enough for goes and comes with the price.
                    if more || (now_low(before, now) && !self.low_told) {
                        self.marks[Kind::Used as usize] = Mark::default();
                    }
                    self.low_told &= !more && !bought(before, now);
                    if let (CreditNews::NotEnough { price: cost, balance: had, .. }, CreditNews::NotEnough { price, balance, .. }) = (before, now)
                        && (cost, had) != (price, balance)
                    {
                        self.marks[Kind::NotEnough as usize].said = false;
                    }
                }
                self.credit = credit.map(|credit| (credit, pass.now));
            }
        }
        let due = Kind::ALL.into_iter().find(|kind| kind.applies(account, news) && !self.marks[*kind as usize].dismissed);
        // A new notice waits until the person lets go of what they drag.
        let shown = &mut self.shown[usize::from(news.is_some())];
        let kind = due.filter(|_| !pass.dragging || due == *shown);
        *shown = kind;
        let left = |focused: &mut Focused| focused.owner == owner && Some(focused.kind) != kind;
        // A Tab in the pass the notice leaves has already moved the focus on.
        let stayed = !pass.focused || pass.in_notice;
        let notice_left = self.focused.take_if(left).is_some_and(|focused| pass.number.saturating_sub(focused.pass) <= 1) && stayed;
        let credits = account.signed_in().is_some() && kind != Some(Kind::BalanceUnknown);
        let focus_lost = self.control_left(pass, account, credits) || notice_left;
        let read = self.reading(pass, account);
        let settled = kind != Some(Kind::NotEnough) || self.credit.is_some_and(|(_, since)| pass.now - since >= SETTLED);
        let say = settled && kind.is_some_and(|kind| !std::mem::replace(&mut self.marks[kind as usize].said, true));
        if matches!(kind, Some(Kind::Offline | Kind::NotResponding)) && Kind::BalanceUnknown.applies(account, news) {
            // One problem is told once: the balance is not known because ArtCraft cannot be reached.
            self.marks[Kind::BalanceUnknown as usize].said = true;
        }
        self.low_shown |= say
            && matches!(self.credit, Some((CreditNews::Low { .. } | CreditNews::Used { low: Some(_), .. }, _)))
            && kind.is_some_and(|kind| kind.credit().is_some());
        self.low_told |= self.low_shown;
        let ready = news.and_then(|news| news.credit).filter(|credit| matches!(credit, CreditNews::Used { .. }));
        if news.is_some() {
            self.said_under.take_if(|said| ready.is_none_or(|ready| more_pictures(*said, ready) || now_low(*said, ready)));
        }
        let known = ready.is_some() && self.said_under.is_some();
        let mark = self.marks[Kind::Used as usize];
        let another = account.signed_in().is_some() && kind.is_some_and(|kind| kind != Kind::Used);
        let say_ready = another && ready.is_some() && !known && !mark.said && !mark.dismissed;
        if say_ready {
            self.said_under = ready;
        }
        let say = say && !(known && kind == Some(Kind::Used));
        Step { owner, kind, news, credits, focus_lost, say, say_ready, read }
    }

    /// Whether the notice that the credits are low was shown since the last call.
    pub(crate) fn take_low_shown(&mut self) -> bool {
        std::mem::take(&mut self.low_shown)
    }

    /// Whether the change of the account took away the control of this page or row that had the focus, or that a closing
    /// dialog would have given it back to; `credits` is whether the credits line shows. Focus the person moved elsewhere
    /// stays there.
    fn control_left(&mut self, pass: Pass, account: &Account, credits: bool) -> bool {
        let Some(held) = self.held.as_mut().filter(|held| held.owner == pass.owner) else { return false };
        if pass.number.saturating_sub(held.pass) > SOON {
            self.held = None;
            return false;
        }
        if pass.covered {
            held.pass = pass.number;
            return false;
        }
        let other_account = held.name.as_ref() != account.signed_in().map(|signed_in| &signed_in.name);
        let lost = !pass.focused && (other_account || (held.on_credits && !credits));
        if lost {
            self.held = None;
        }
        lost
    }

    /// Follows a Refresh the person pressed: the balance once its reading ends. A reading that failed makes its notice
    /// news again.
    fn reading(&mut self, pass: Pass, account: &Account) -> Option<u64> {
        let Some(signed_in) = account.signed_in() else {
            self.asked = Asked::No;
            return None;
        };
        let running = signed_in.reading();
        let ended = match self.asked {
            Asked::No => false,
            Asked::Pressed { .. } if running => {
                self.asked = Asked::Reading;
                false
            }
            // The app may have read between two passes, or answered with the balance it has.
            Asked::Pressed { at, balance } => signed_in.balance != balance || pass.now - at >= ANSWERED,
            Asked::Reading => !running,
        };
        if !ended {
            return None;
        }
        self.asked = Asked::No;
        match signed_in.balance {
            Balance::Known(credits) => Some(credits),
            Balance::Unknown(_) => {
                // The notice about the connection stands in its place while ArtCraft cannot be reached.
                self.marks[Kind::BalanceUnknown as usize].said = false;
                self.still_out_of_reach();
                None
            }
            Balance::Loading => None,
        }
    }

    /// Follows what the person asked for on a page or row, and where its focus is.
    pub(crate) fn asked_for(&mut self, ui: &Ui, account: &Account, action: Option<AccountAction>, focus: FocusIn) {
        let ctx = ui.ctx();
        if measure::active(ctx) {
            return;
        }
        let pass = ctx.cumulative_pass_nr();
        let signed_in = account.signed_in();
        if focus.panel {
            let name = signed_in.map(|signed_in| signed_in.name.clone());
            self.held = Some(Held { owner: ui.scope_id(), name, on_credits: focus.credits, pass });
        }
        if let (Some(AccountAction::Refresh), Some(signed_in)) = (action, signed_in) {
            self.asked = Asked::Pressed { at: clock(ctx), balance: signed_in.balance };
            request_repaint(ctx);
        }
    }

    /// The password storage did not let the app read the sign-in on the person's [`AccountAction::TryAgain`] either: the
    /// next pass announces the notice again.
    pub fn still_locked(&mut self) {
        self.marks[Kind::Locked as usize].said = false;
    }

    /// ArtCraft could not be reached on the person's
    /// [`GenerateAction::RetryConnection`](crate::GenerateAction::RetryConnection) either: the next pass announces the
    /// notice again.
    pub fn still_out_of_reach(&mut self) {
        for kind in [Kind::Offline, Kind::NotResponding] {
            self.marks[kind as usize].said = false;
        }
    }

    /// Draws the notice of `step`, when there is one, and reports what the person pressed. Dismissing it takes effect in
    /// the next pass. With `invites` the page's invitation to sign in stands under a signed-out account's notice, which
    /// then has no Sign In of its own.
    pub(crate) fn show(&mut self, ui: &mut Ui, app: &str, account: &Account, step: &Step, invites: bool) -> Option<NoticePress> {
        let kind = step.kind?;
        let ctx = ui.ctx().clone();
        let env = Env::of(ui);
        let words = env.words::<ArtCraftWords>();
        let actions = if invites && matches!(kind, Kind::NotAccepted | Kind::Ended) { &[] } else { actions(kind, step.news) };
        let tone = match kind {
            Kind::Locked | Kind::NotAccepted | Kind::Ended | Kind::Offline | Kind::NotResponding | Kind::BalanceUnknown | Kind::NotEnough => {
                Tone::Warn
            }
            Kind::Used => Tone::Good,
            Kind::Low | Kind::OtherApp => Tone::Info,
        };
        let mut notice = card(tone, message(kind, &env, &words, app, account, step.news)).footer_actions().button_actions();
        // Credits go to the account the website is signed in to, so its name stands above the button that buys them.
        if let Some(signed_in) = account.signed_in().filter(|_| actions.contains(&BUY)) {
            let check = one_ending(&words.check_website_short.fill(&[("name", &signed_in.name.short())]));
            notice = notice.content(text_in_own_direction(&env, check).role(TypeRole::Label).shade(Shade::Muted), |_| ());
        }
        // While the app reads, the button that asks for a reading says so. It keeps its place and the focus, so nothing
        // moves under the pointer, and a press asks for no second reading.
        let reading = account.signed_in().is_some_and(SignedIn::reading);
        for press in actions {
            let waits = reading && *press == NoticePress::Account(AccountAction::Refresh);
            let label = if waits { words.credits_loading.clone() } else { label(*press, kind, &words) };
            let mut button = NoticeAction::new(label).loading(waits);
            if *press == BUY {
                button = button.tooltip(words.opens_browser.clone());
            }
            notice = notice.action(if *press == NoticePress::Account(AccountAction::TryAgain) { button.primary() } else { button });
        }
        // The notice takes the focus where no Refresh of a credits line stands to take it.
        if step.focus_lost && (kind == Kind::Locked || (kind == Kind::BalanceUnknown && !step.credits)) {
            notice = notice.request_focus(FocusRequest::Take);
        }
        if !kind.stays() {
            notice = notice.dismiss();
        }
        let credit = kind.credit();
        let draw = |ui: &mut Ui| with_flat_cards(ui, |ui| notice.show(ui));
        let (out, focused) = focus_in_run(&ctx, || if credit.is_some() { with_credit_dismiss(ui, &words, draw) } else { draw(ui) });
        if measure::active(&ctx) {
            return None;
        }
        if focused.is_some() {
            self.focused = Some(Focused { owner: step.owner, kind, id: out.response.id, pass: ctx.cumulative_pass_nr() });
        }
        if out.dismissed {
            self.marks[kind as usize].dismissed = true;
            request_repaint(&ctx);
        }
        let pressed = out.action.and_then(|at| actions.get(at)).copied();
        pressed.or(credit.filter(|_| out.dismissed).map(NoticePress::Dismissed))
    }
}

/// Shows `content` with the Close of its notices named for a notice about credits.
fn with_credit_dismiss<R>(ui: &mut Ui, words: &ArtCraftWords, content: impl FnOnce(&mut Ui) -> R) -> R {
    let rows = craft_ui::notices::NoticeWords::WORDS.iter().find(|word| word.id == "notice.dismiss");
    let rows = rows.map(|word| WordRows::new().row(*word, words.dismiss_credit.as_str()));
    with_env(ui, |overrides| overrides.words = rows.map(WordsOverride::Overlay), content)
}

/// The buttons of the notice `kind`, in reading order.
const fn actions(kind: Kind, news: Option<News>) -> &'static [NoticePress] {
    const SIGN_IN: NoticePress = NoticePress::Account(AccountAction::SignIn);
    match kind {
        Kind::Locked => &[NoticePress::Account(AccountAction::TryAgain), SIGN_IN],
        Kind::NotAccepted | Kind::Ended => &[SIGN_IN],
        Kind::Offline | Kind::NotResponding => &[NoticePress::Reconnect],
        Kind::BalanceUnknown => &[NoticePress::Account(AccountAction::Refresh)],
        Kind::NotEnough | Kind::Low => &[BUY],
        Kind::Used => match news {
            Some(News { credit: Some(CreditNews::Used { low: Some(_), .. }), .. }) => &[BUY],
            _ => &[],
        },
        Kind::OtherApp => &[NoticePress::Account(AccountAction::UseAnother)],
    }
}

fn label(press: NoticePress, kind: Kind, words: &ArtCraftWords) -> Label {
    match press {
        NoticePress::Account(AccountAction::TryAgain) | NoticePress::Reconnect => words.try_again.clone(),
        NoticePress::Account(AccountAction::SignIn) if kind == Kind::Locked => words.sign_in_again.clone(),
        NoticePress::Account(AccountAction::Refresh) => words.refresh.clone(),
        NoticePress::Account(AccountAction::UseAnother) => words.use_another.clone(),
        BUY => words.buy.clone(),
        _ => words.sign_in.clone(),
    }
}

/// What the notice `kind` says about `account` and `news`.
fn message(kind: Kind, env: &Env, words: &ArtCraftWords, app: &str, account: &Account, news: Option<News>) -> String {
    match kind {
        Kind::Locked => words.locked.fill(&[("app", app)]),
        Kind::NotAccepted => words.not_accepted.as_str().to_owned(),
        Kind::Ended if news.is_some() => words.signed_out_pictures.as_str().to_owned(),
        Kind::Ended => words.signed_out.as_str().to_owned(),
        Kind::OtherApp => words.other_app.as_str().to_owned(),
        Kind::Offline => words.offline.fill(&[("app", app)]),
        Kind::NotResponding => words.service_silent.as_str().to_owned(),
        Kind::BalanceUnknown => match account.signed_in().map(|signed_in| signed_in.balance) {
            Some(Balance::Unknown(Some(last))) => last_balance_text(env, words, last),
            _ => words.balance_unknown.as_str().to_owned(),
        },
        Kind::NotEnough | Kind::Used | Kind::Low => {
            news.and_then(|news| news.credit).map(|credit| credit_text(credit, env, words)).unwrap_or_default()
        }
    }
}

/// `credit` in sentences.
fn credit_text(credit: CreditNews, env: &Env, words: &ArtCraftWords) -> String {
    let number = |n: u64| env.format().integer(n);
    let credits = |n: u64| credits_text(env, words, n);
    match credit {
        CreditNews::NotEnough { price, balance, smaller_exists } => {
            let more = number(price.saturating_sub(balance));
            let text = words.not_enough.fill(&[("credits", &credits(price)), ("balance", &number(balance)), ("more", &more)]);
            if smaller_exists { format!("{text} {}", words.smaller_size.as_str()) } else { text }
        }
        CreditNews::Used { pictures, credits: used, left, low } => {
            let ready = match pictures {
                0 | 1 => words.picture_ready.fill(&[("credits", &credits(used))]),
                _ => words.pictures_ready.fill(&[("count", &number(pictures.into())), ("credits", &credits(used))]),
            };
            let rest = match (left, low) {
                (None, _) => return ready,
                (Some(left), None) => words.have_left.fill(&[("left", &number(left))]),
                (Some(left), Some(low)) => {
                    words.have_left_for.fill(&[("left", &number(left)), ("pictures", &words.more_pictures.text(low, &number(low)))])
                }
            };
            format!("{ready} {rest}")
        }
        CreditNews::Low { balance, pictures } => {
            let pictures = words.some_pictures.text(pictures, &number(pictures));
            words.credits_low.fill(&[("credits", &credits(balance)), ("pictures", &pictures)])
        }
    }
}
