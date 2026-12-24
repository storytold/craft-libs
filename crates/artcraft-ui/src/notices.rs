//! The notice under the account row: which one is due, what has been said, and what the person dismissed.

use craft_theme::variant::Tone;
use craft_ui::contract::{Props as _, Show as _};
use craft_ui::notices::NoticeAction;
use craft_ui::runtime::access::{Politeness, announce};
use craft_ui::runtime::env::{Env, Overrides, Word, WordRows, WordsOverride, with_env};
use craft_ui::runtime::focus::{FocusRequest, focus_in_run, has, has_any};
use craft_ui::runtime::frame::{clock, request_repaint, request_repaint_after};
use craft_ui::runtime::measure;
use craft_ui::runtime::overlay::covered_by_modal;
use craft_ui::runtime::words::CommonWords;
use egui::{Id, Ui};

use crate::account::{Account, AccountAction, AccountName, Balance, SignedIn, SignedOut, credits_text, last_balance_text};
use crate::look::{card, with_flat_cards};
use crate::words::ArtCraftWords;

/// The notices, the most pressing first: one shows at a time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    Locked,
    NotAccepted,
    Ended,
    BalanceUnknown,
    OtherApp,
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

/// How many passes later a lost focus still counts as lost from the page or row: the focus leaves a closing dialog in
/// a pass or two.
const SOON: u64 = 3;

/// What the account screens remember between passes: the notice shown, whether it was announced or dismissed, and a
/// Refresh under way. Keep one for the whole app and give it to every [`AccountPage`](crate::AccountPage) and
/// [`AccountRow`](crate::AccountRow), so that a notice is announced once however many of them show it.
#[derive(Clone, Debug, Default)]
pub struct AccountNotices {
    marks: [Mark; 5],
    /// The notice the last pass showed.
    shown: Option<Kind>,
    /// Where a control of the notice last had the focus.
    focused: Option<Focused>,
    /// The page or row that last had the focus.
    held: Option<Held>,
    /// The account the marks are about.
    account: Option<AccountName>,
    asked: Asked,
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
    /// The credits line shows. It gives way to the notice that says the balance is not known, which has a Refresh of its
    /// own, until a reading succeeds.
    pub(crate) credits: bool,
    /// The control of `owner` that had the focus is gone, with its notice or with the account: the focus belongs on the
    /// control that stands now.
    pub(crate) focus_lost: bool,
    /// The notice is new to the person.
    say: bool,
    /// The balance the person asked for has arrived.
    read: Option<u64>,
}

impl Kind {
    /// The notice `account` calls for.
    fn due(account: &Account) -> Option<Kind> {
        match account {
            Account::Locked(_) => Some(Kind::Locked),
            Account::SignedOut(SignedOut::NotAccepted) => Some(Kind::NotAccepted),
            Account::SignedOut(SignedOut::Ended) => Some(Kind::Ended),
            Account::SignedOut(SignedOut::ByChoice) => None,
            Account::SignedIn(SignedIn { balance: Balance::Unknown(_), .. }) => Some(Kind::BalanceUnknown),
            Account::SignedIn(signed_in) => signed_in.from_other_app.then_some(Kind::OtherApp),
        }
    }

    /// Whether what the notice was about is over with `account`, so that the next time is news again.
    fn is_over(self, account: &Account) -> bool {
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
        }
    }

    const ALL: [Kind; 5] = [Kind::Locked, Kind::NotAccepted, Kind::Ended, Kind::BalanceUnknown, Kind::OtherApp];
}

impl AccountNotices {
    /// Nothing shown or said yet.
    pub fn new() -> Self {
        AccountNotices::default()
    }

    /// Settles what this pass shows for `account` and announces what is new. A measuring run changes and announces
    /// nothing.
    pub(crate) fn settle(&mut self, ui: &Ui, app: &str, account: &Account) -> Step {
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
            return self.clone().advance(pass, account);
        }
        let step = self.advance(pass, account);
        if let Asked::Pressed { at, .. } = self.asked {
            request_repaint_after(ctx, at + ANSWERED - pass.now);
        }
        let env = Env::of(ui);
        let words = env.words::<ArtCraftWords>();
        if let Some(kind) = step.kind.filter(|_| step.say) {
            announce(ctx, message(kind, &env, &words, app, account), Politeness::Polite);
        }
        if let Some(credits) = step.read {
            announce(ctx, credits_text(&env, &words, credits), Politeness::Polite);
        }
        step
    }

    fn advance(&mut self, pass: Pass, account: &Account) -> Step {
        let owner = pass.owner;
        let name = account.name();
        if name.is_some() && name != self.account.as_ref() {
            self.account = name.cloned();
            for kind in [Kind::Locked, Kind::BalanceUnknown, Kind::OtherApp] {
                self.marks[kind as usize] = Mark::default();
            }
            self.asked = Asked::No;
        }
        for kind in Kind::ALL {
            if kind.is_over(account) {
                self.marks[kind as usize] = Mark::default();
            }
        }
        let due = Kind::due(account).filter(|kind| !self.marks[*kind as usize].dismissed);
        // A new notice waits until the person lets go of what they drag.
        let kind = due.filter(|_| !pass.dragging || due == self.shown);
        let left = |focused: &mut Focused| focused.owner == owner && Some(focused.kind) != kind;
        // A Tab in the pass the notice leaves has already moved the focus on.
        let stayed = !pass.focused || pass.in_notice;
        let notice_left = self.focused.take_if(left).is_some_and(|focused| pass.number.saturating_sub(focused.pass) <= 1) && stayed;
        let credits = account.signed_in().is_some() && kind != Some(Kind::BalanceUnknown);
        let focus_lost = self.control_left(pass, account, credits) || notice_left;
        self.shown = kind;
        let read = self.reading(pass, account);
        let say = kind.is_some_and(|kind| !std::mem::replace(&mut self.marks[kind as usize].said, true));
        Step { owner, kind, credits, focus_lost, say, read }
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
                self.marks[Kind::BalanceUnknown as usize].said = false;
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

    /// Draws the notice of `step`, when there is one, and reports its action. Dismissing it takes effect in the next
    /// pass. With `invites` the page's invitation to sign in stands under a signed-out account's notice, which then has
    /// no Sign In of its own.
    pub(crate) fn show(&mut self, ui: &mut Ui, app: &str, account: &Account, step: &Step, invites: bool) -> Option<AccountAction> {
        let kind = step.kind?;
        let ctx = ui.ctx().clone();
        let env = Env::of(ui);
        let words = env.words::<ArtCraftWords>();
        let actions = if invites && matches!(kind, Kind::NotAccepted | Kind::Ended) { &[] } else { actions(kind) };
        let tone = match kind {
            Kind::Locked | Kind::NotAccepted | Kind::Ended | Kind::BalanceUnknown => Tone::Warn,
            Kind::OtherApp => Tone::Info,
        };
        let mut notice = card(tone, message(kind, &env, &words, app, account)).footer_actions().button_actions();
        // While the app reads, the button that asks for a reading says so. It keeps its place and the focus, so nothing
        // moves under the pointer, and a press asks for no second reading.
        let reading = account.signed_in().is_some_and(SignedIn::reading);
        let waits = |action: AccountAction| reading && action == AccountAction::Refresh;
        for action in actions {
            let label = if waits(*action) { words.credits_loading.clone() } else { label(*action, kind, &words) };
            notice = notice.action(NoticeAction::new(label));
        }
        let close = kind == Kind::Locked;
        // The notice takes the focus where no Refresh of a credits line stands to take it.
        if step.focus_lost && (close || (kind == Kind::BalanceUnknown && !step.credits)) {
            notice = notice.request_focus(FocusRequest::Take);
        }
        if close {
            notice = notice.action(NoticeAction::new(env.words::<CommonWords>().close.clone()));
        } else if kind != Kind::BalanceUnknown {
            notice = notice.dismiss();
        }
        let dismiss = WordRows::new().row(Word::keyed("notice.dismiss", "Dismiss"), words.dismiss.as_str());
        let dismiss = |overrides: &mut Overrides| overrides.words = Some(WordsOverride::Overlay(dismiss));
        let (out, focused) = focus_in_run(&ctx, || with_flat_cards(ui, |ui| with_env(ui, dismiss, |ui| notice.show(ui))));
        if measure::active(&ctx) {
            return None;
        }
        if focused.is_some() {
            self.focused = Some(Focused { owner: step.owner, kind, id: out.response.id, pass: ctx.cumulative_pass_nr() });
        }
        if out.dismissed || (close && out.action == Some(actions.len())) {
            self.marks[kind as usize].dismissed = true;
            request_repaint(&ctx);
        }
        out.action.and_then(|at| actions.get(at)).copied().filter(|action| !waits(*action))
    }
}

/// The actions of the notice `kind`, in reading order.
const fn actions(kind: Kind) -> &'static [AccountAction] {
    match kind {
        Kind::Locked => &[AccountAction::TryAgain, AccountAction::SignIn],
        Kind::NotAccepted | Kind::Ended => &[AccountAction::SignIn],
        Kind::BalanceUnknown => &[AccountAction::Refresh],
        Kind::OtherApp => &[AccountAction::UseAnother],
    }
}

fn label(action: AccountAction, kind: Kind, words: &ArtCraftWords) -> craft_ui::runtime::env::Label {
    match action {
        AccountAction::TryAgain => words.try_again.clone(),
        AccountAction::SignIn if kind == Kind::Locked => words.sign_in_again.clone(),
        AccountAction::Refresh => words.refresh.clone(),
        AccountAction::UseAnother => words.use_another.clone(),
        _ => words.sign_in.clone(),
    }
}

/// What the notice `kind` says about `account`.
fn message(kind: Kind, env: &Env, words: &ArtCraftWords, app: &str, account: &Account) -> String {
    let name = account.name().map(AccountName::short).unwrap_or_default();
    match kind {
        Kind::Locked => words.locked.fill(&[("name", &name), ("app", app)]),
        Kind::NotAccepted => words.not_accepted.as_str().to_owned(),
        Kind::Ended => words.signed_out.as_str().to_owned(),
        Kind::OtherApp => words.other_app.fill(&[("name", &name)]),
        Kind::BalanceUnknown => match account.signed_in().map(|signed_in| signed_in.balance) {
            Some(Balance::Unknown(Some(last))) => last_balance_text(env, words, last),
            _ => words.balance_unknown.as_str().to_owned(),
        },
    }
}
