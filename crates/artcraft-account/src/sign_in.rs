//! Signing in through the browser: one request, then a wait until the person approves it.
use crate::{
    account::SessionCheck,
    clock::CancelToken,
    confirm::UnconfirmedSignIn,
    craft_id::{SignInWay, sign_in::BrowserReturn},
    error::{Error, ErrorKind},
    http::{Fail, Reply, server_time},
    service::Core,
    session::{Session, StillOpen, Unsaved},
};
use craft_suite_account::Secret;
use jiff::Timestamp;
use serde_json::{Value, json};
use std::{fmt, sync::Arc, time::Duration};

const APPROVAL_PAGE: &str = "https://app.getartcraft.com/login/desktop#approval_token=";
/// The page the server names when it runs on this computer.
const LOCAL_APPROVAL_PAGE: &str = "http://localhost:4201/login/desktop#approval_token=";
/// The server's device and approval tokens: 32 bytes in URL-safe base64.
const TOKEN_LEN: usize = 43;
const CODE_LEN: usize = 8;
/// The letters the server draws a code from.
const CODE_LETTERS: &str = "BCDFGHJKLMNPQRSTVWXZ";
/// The longest a request is waited for, and the length used when the end time makes no sense.
const LONGEST: Duration = Duration::from_secs(20 * 60);
/// The shortest pause between questions, and the longest this crate chooses.
const MIN_PAUSE: Duration = Duration::from_secs(5);
const MAX_PAUSE: Duration = Duration::from_secs(30);
/// The longest pause the server can ask for. A longer one could outlast the request, and an
/// approval would be missed.
const MAX_ASKED_PAUSE: Duration = Duration::from_secs(120);
/// How long before the end the last question is sent. After the end the server gives no session.
const LAST_QUESTION: Duration = Duration::from_secs(2);
/// How long to keep asking whose session it is.
const LOOKUP: Duration = Duration::from_secs(60);

/// What a waiting screen shows. Reported when it changes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WaitState {
    /// The server answers, and the person has not decided yet. A wait starts like this.
    Waiting,
    /// The last question got no usable answer. The next one follows by itself.
    Interrupted,
}

/// Why a sign-in ended without an account.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum EndReason {
    /// The person declined it in the browser.
    Declined,
    /// Nobody approved it in time.
    Expired,
    /// The [`CancelToken`] stopped it.
    Cancelled,
    /// Anything else, such as an answer this version does not know.
    Failed(Error),
}

/// A sign-in that ended without an account. Nothing was saved.
#[derive(Debug)]
#[non_exhaustive]
pub struct SignInEnded {
    /// Why it ended.
    pub reason: EndReason,
    /// A session arrived and could not be ended. Tell the person and offer to try again.
    pub still_open: Option<StillOpen>,
    /// An answer that may have held a session was lost and could not be asked for again. When
    /// there was a session, ArtCraft accepts it until it expires and nothing here can end it.
    pub maybe_open: bool,
}

impl SignInEnded {
    fn unsure(reason: EndReason, maybe_open: bool) -> Self {
        Self { reason, still_open: None, maybe_open }
    }
}

impl From<EndReason> for SignInEnded {
    fn from(reason: EndReason) -> Self {
        Self::unsure(reason, false)
    }
}

/// A sign-in waiting for the browser. Dropping it before [`Self::wait`] forgets the request; no
/// session exists yet.
pub struct PendingSignIn {
    core: Arc<Core>,
    link: Secret,
    /// On the core's clock.
    ends: Duration,
    step: Step,
}

/// What the wait is for.
enum Step {
    /// The website's answer about this request.
    Website(Challenge),
    /// The browser itself, with an answer of Craft ID.
    CraftId(Box<BrowserReturn>),
}

struct Challenge {
    device_token: Secret,
    code: String,
    interval: Duration,
}

impl fmt::Debug for PendingSignIn {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PendingSignIn").finish_non_exhaustive()
    }
}

impl PendingSignIn {
    pub(crate) fn start(core: &Arc<Core>) -> Result<Self, Error> {
        match core.sign_in {
            SignInWay::Website => Self::start_website(core),
            SignInWay::CraftId => Self::start_craft_id(core),
        }
    }

    fn start_craft_id(core: &Arc<Core>) -> Result<Self, Error> {
        let craft_id = core.http.craft_id().map_err(|fail| fail.error)?;
        let (step, link) = BrowserReturn::start(craft_id, &core.http)?;
        let ends = core.clock.now().saturating_add(LONGEST);
        Ok(Self { core: Arc::clone(core), link, ends, step: Step::CraftId(Box::new(step)) })
    }

    fn start_website(core: &Arc<Core>) -> Result<Self, Error> {
        // The server made the request at some time after this, so an answer that took long to arrive
        // does not move the end past the server's.
        let (asked, asked_at) = (core.clock.now(), Timestamp::now());
        let reply = core.http.post("/v1/login_challenges/create", &json!({}), None).map_err(|fail| fail.error)?;
        let text = |field: &str| reply.body.get(field).and_then(Value::as_str);
        let link = text("verification_url").unwrap_or_default();
        if !is_approval_link(link, core.local) {
            let message = "ArtCraft sent an address that is not its approval page, so it was not opened";
            return Err(Error::new(ErrorKind::Provider, message));
        }
        let device_token = text("device_token").filter(|t| is_token(t));
        let code = text("confirmation_code").filter(|c| c.len() == CODE_LEN && c.chars().all(|c| CODE_LETTERS.contains(c)));
        let (Some(device_token), Some(code)) = (device_token, code) else {
            return Err(Fail::unexpected().error);
        };
        let interval = reply.body.get("poll_interval_seconds").and_then(Value::as_u64);
        let challenge = Challenge {
            device_token: Secret::new(device_token),
            code: code.to_owned(),
            interval: interval.map_or(MIN_PAUSE, Duration::from_secs).clamp(MIN_PAUSE, MAX_ASKED_PAUSE),
        };
        Ok(Self {
            link: Secret::new(link),
            ends: asked.saturating_add(lifetime(&reply, asked_at)),
            core: Arc::clone(core),
            step: Step::Website(challenge),
        })
    }

    /// Which way this sign-in goes.
    pub fn way(&self) -> SignInWay {
        match self.step {
            Step::Website(_) => SignInWay::Website,
            Step::CraftId(_) => SignInWay::CraftId,
        }
    }

    /// The page to open in the browser. Anyone who has it can approve the sign-in with their own
    /// account, so do not show or log it. The page of [`SignInWay::CraftId`] works in a browser on
    /// this computer only.
    pub fn link(&self) -> &Secret {
        &self.link
    }

    /// The code to compare with the one in the browser, as `BCDF-GHJK`. It is empty for
    /// [`SignInWay::CraftId`], which has none: the browser comes back to this computer itself.
    pub fn code(&self) -> String {
        match &self.step {
            Step::Website(challenge) => {
                let (start, end) = challenge.code.split_at(CODE_LEN / 2);
                format!("{start}-{end}")
            }
            Step::CraftId(_) => String::new(),
        }
    }

    /// How long the request can still be approved.
    pub fn time_left(&self) -> Duration {
        self.ends.saturating_sub(self.core.clock.now())
    }

    /// Waits until the person decides in the browser. Blocks.
    ///
    /// For [`SignInWay::Website`] it asks the server again and again. An interrupted connection
    /// is asked again, always about this same request. A cancel stops the questions; when an
    /// answer already on its way brings a session, that session is ended. When the last answer was
    /// lost, it may have held a session. The server repeats it until the request ends, so a cancel
    /// then asks up to three more times to end it. A cancel made inside `on_change` counts too.
    ///
    /// After a cancel this can take up to 4 minutes 20 seconds with the default time limits: the
    /// question on its way, three more, and three attempts to end the session. Close the dialog at
    /// once, let this finish in the background, and speak up only when
    /// [`SignInEnded::still_open`] or [`SignInEnded::maybe_open`] is set.
    ///
    /// For [`SignInWay::CraftId`] it listens on this computer for the browser's return, and then asks
    /// Craft ID for the session. That question is sent once, because its code works once. A cancel
    /// before the browser is back ends the wait at once. After that, a session that arrives is ended.
    ///
    /// # Errors
    /// Every end other than an approved account.
    pub fn wait(self, cancel: &CancelToken, on_change: &mut dyn FnMut(WaitState)) -> Result<UnconfirmedSignIn, SignInEnded> {
        match &self.step {
            Step::Website(challenge) => self.wait_for_approval(challenge, cancel, on_change),
            Step::CraftId(browser) => {
                let unsaved = browser.wait(&self.core, cancel, self.ends)?;
                identify(&self.core, unsaved, cancel, Pace::new(MIN_PAUSE, on_change))
            }
        }
    }

    fn wait_for_approval(
        &self,
        challenge: &Challenge,
        cancel: &CancelToken,
        on_change: &mut dyn FnMut(WaitState),
    ) -> Result<UnconfirmedSignIn, SignInEnded> {
        let mut pace = Pace::new(challenge.interval, on_change);
        let mut answer_lost = false;
        let stopped = |reason| if cancel.is_cancelled() { EndReason::Cancelled } else { reason };
        let mut first = true;
        loop {
            // Read once, so the time cannot pass the last question between the check and the pause.
            let left = self.time_left();
            // A wait that starts this close to the end asks at once: the pause would end with the request.
            let late = std::mem::take(&mut first) && left <= LAST_QUESTION;
            let pause = if late { Duration::ZERO } else { next_pause(left, pace.pause) };
            self.core.clock.pause(pause, Some(cancel));
            if cancel.is_cancelled() {
                return Err(if answer_lost { self.collect(challenge) } else { EndReason::Cancelled.into() });
            }
            if self.time_left().is_zero() {
                return Err(SignInEnded::unsure(EndReason::Expired, answer_lost));
            }
            let (reason, maybe_open) = match self.ask(challenge) {
                Ok(Answer::Waiting) => {
                    answer_lost = false;
                    pace.answered();
                    continue;
                }
                Ok(Answer::Session(session)) => {
                    let unsaved = Unsaved::new(Arc::clone(&self.core), session);
                    return identify(&self.core, unsaved, cancel, pace);
                }
                // A session under a state this version does not know is not trusted or left open.
                Ok(Answer::Stray(session)) => {
                    let unsaved = Unsaved::new(Arc::clone(&self.core), session);
                    return Err(end(unsaved, stopped(EndReason::Failed(unknown_state()))));
                }
                Err(fail) if fail.again => {
                    answer_lost |= fail.lost;
                    pace.interrupted(&fail);
                    continue;
                }
                Ok(Answer::OutOfReach(error)) => (EndReason::Failed(error), true),
                Ok(Answer::Declined) => (EndReason::Declined, false),
                Ok(Answer::Ended(reason)) => (reason, answer_lost),
                Err(fail) => (EndReason::Failed(fail.error), answer_lost),
            };
            return Err(SignInEnded::unsure(stopped(reason), maybe_open));
        }
    }

    /// Fetches the session a lost answer may have held, and ends it.
    fn collect(&self, challenge: &Challenge) -> SignInEnded {
        let asked = self.core.retry(|| self.ask(challenge).map_err(|fail| fail.error));
        match asked {
            Ok(Answer::Session(session) | Answer::Stray(session)) => {
                let unsaved = Unsaved::new(Arc::clone(&self.core), session);
                end(unsaved, EndReason::Cancelled)
            }
            Ok(Answer::Waiting | Answer::Declined) => EndReason::Cancelled.into(),
            _ => SignInEnded::unsure(EndReason::Cancelled, true),
        }
    }

    fn ask(&self, challenge: &Challenge) -> Result<Answer, Fail> {
        let body = json!({ "device_token": challenge.device_token.expose() });
        let reply = self.core.http.post("/v1/login_challenges/poll", &body, None)?;
        Ok(Answer::read(&reply.body))
    }
}

/// Finds out whose session it is, so the person can be asked before it is saved.
fn identify(core: &Core, unsaved: Unsaved, cancel: &CancelToken, mut pace: Pace<'_>) -> Result<UnconfirmedSignIn, SignInEnded> {
    pace.pause = pace.usual;
    // The session is out, so the end of the request no longer matters.
    let give_up = core.clock.now().saturating_add(LOOKUP);
    loop {
        let checked = match unsaved.session() {
            Some(session) if !cancel.is_cancelled() => core.check(session),
            _ => return Err(end(unsaved, EndReason::Cancelled)),
        };
        let reason = match checked {
            _ if cancel.is_cancelled() => EndReason::Cancelled,
            Ok(SessionCheck::SignedIn(account)) => {
                // The app's own code runs here and can cancel.
                pace.answered();
                if !cancel.is_cancelled() {
                    return Ok(UnconfirmedSignIn { unsaved, account });
                }
                EndReason::Cancelled
            }
            Ok(_) => EndReason::Failed(Error::new(ErrorKind::Auth, "ArtCraft did not accept the new sign-in")),
            Err(fail) if fail.again && core.clock.now() < give_up => {
                pace.interrupted(&fail);
                let left = give_up.saturating_sub(core.clock.now());
                core.clock.pause(pace.pause.min(left), Some(cancel));
                continue;
            }
            Err(fail) => EndReason::Failed(fail.error),
        };
        return Err(end(unsaved, reason));
    }
}

/// Shortens the pause so the last question comes just before the request ends, `left` from now.
fn next_pause(left: Duration, usual: Duration) -> Duration {
    let last = left.saturating_sub(LAST_QUESTION);
    usual.min(if last.is_zero() { left } else { last })
}

pub(crate) fn end(unsaved: Unsaved, reason: EndReason) -> SignInEnded {
    SignInEnded { reason, still_open: unsaved.end().err(), maybe_open: false }
}

/// What the server says about a login request.
enum Answer {
    Waiting,
    Session(Session),
    Stray(Session),
    /// The server gave a session out, and this answer does not hold a usable one.
    OutOfReach(Error),
    Declined,
    Ended(EndReason),
}

impl Answer {
    fn read(body: &Value) -> Self {
        let text = |field: &str| body.get(field).and_then(Value::as_str);
        let status = text("status");
        if let Some(value) = text("maybe_signed_session") {
            return match (status, Session::website(value)) {
                (Some("redeemed"), Some(session)) => Self::Session(session),
                (_, Some(session)) => Self::Stray(session),
                (_, None) => Self::OutOfReach(Fail::unexpected().error),
            };
        }
        match (status, text("maybe_failure_type")) {
            (Some("pending" | "approved"), _) => Self::Waiting,
            (Some("redeemed"), _) => Self::OutOfReach(Fail::unexpected().error),
            (Some("failed"), Some("user_declined")) => Self::Declined,
            (Some("failed"), Some("expired")) => Self::Ended(EndReason::Expired),
            _ => Self::Ended(EndReason::Failed(unknown_state())),
        }
    }
}

fn unknown_state() -> Error {
    Error::new(ErrorKind::Provider, "ArtCraft answered the sign-in in a way this version does not know")
}

/// How long to pause between questions, and what the screen shows meanwhile.
struct Pace<'a> {
    usual: Duration,
    pause: Duration,
    shown: WaitState,
    on_change: &'a mut dyn FnMut(WaitState),
}

impl<'a> Pace<'a> {
    fn new(usual: Duration, on_change: &'a mut dyn FnMut(WaitState)) -> Self {
        Self { usual, pause: usual, shown: WaitState::Waiting, on_change }
    }

    fn answered(&mut self) {
        self.pause = self.usual;
        self.show(WaitState::Waiting);
    }

    /// Doubles the pause, or takes the server's own, up to [`MAX_ASKED_PAUSE`], when it is longer.
    fn interrupted(&mut self, fail: &Fail) {
        let asked = Duration::from_secs(fail.error.retry_after_secs.unwrap_or(0)).min(MAX_ASKED_PAUSE);
        let doubled = self.pause.saturating_mul(2).min(MAX_PAUSE);
        self.pause = doubled.max(self.usual).max(asked);
        self.show(WaitState::Interrupted);
    }

    fn show(&mut self, state: WaitState) {
        if self.shown != state {
            self.shown = state;
            (self.on_change)(state);
        }
    }
}

fn is_token(text: &str) -> bool {
    text.len() == TOKEN_LEN && text.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
}

/// Accepts the approval page with one token and nothing else.
fn is_approval_link(link: &str, local: bool) -> bool {
    let token = link.strip_prefix(APPROVAL_PAGE).or_else(|| link.strip_prefix(LOCAL_APPROVAL_PAGE).filter(|_| local));
    token.is_some_and(is_token)
}

/// How long the request lasts, from the server's own two times so a wrong clock on this computer
/// does not matter. An answer without the server's time is measured from `asked_at`, when this
/// computer asked.
fn lifetime(reply: &Reply, asked_at: Timestamp) -> Duration {
    let ends = reply.body.get("expires_at").and_then(Value::as_str).and_then(|t| t.parse::<Timestamp>().ok());
    let now = server_time(reply.date.as_deref()).unwrap_or(asked_at);
    ends.and_then(|ends| Duration::try_from(ends.duration_since(now)).ok()).filter(|left| !left.is_zero() && *left <= LONGEST).unwrap_or(LONGEST)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_real_service_cannot_send_people_to_a_page_on_this_computer() {
        let link = format!("{LOCAL_APPROVAL_PAGE}{}", "a".repeat(TOKEN_LEN));
        assert!(is_approval_link(&link, true));
        assert!(!is_approval_link(&link, false));
    }
}
