//! What every part of an account shares: the HTTP calls, the clock, and ending a session.
use crate::{
    account::{Account, Credits, SessionCheck},
    clock::Clock,
    craft_id::SignInWay,
    error::{Error, ErrorKind},
    http::{Fail, Http},
    session::{Kind, Session},
};
use serde_json::{Value, json};
use std::{sync::Arc, time::Duration};

/// How often a call that is safe to repeat is made.
const ATTEMPTS: u32 = 3;
/// The pause before the second attempt. Each later one doubles.
const FIRST_PAUSE: Duration = Duration::from_secs(1);
/// The longest all pauses of one call may take together.
const ALL_PAUSES: Duration = Duration::from_secs(30);

pub(crate) struct Core {
    pub http: Http,
    pub clock: Arc<dyn Clock>,
    /// The service is on this computer, so its approval page is too.
    pub local: bool,
    /// How the next sign-in goes.
    pub sign_in: SignInWay,
}

impl Core {
    /// Asks who the session belongs to. The server answers 200 with `logged_in: false` for an
    /// ended session and 401 for one it cannot read.
    pub fn check(&self, session: &Session) -> Result<SessionCheck, Fail> {
        let body = match self.http.get("/v1/session", session) {
            Ok(reply) => reply.body,
            // Craft ID gave no new token, so ArtCraft was not asked.
            Err(fail) if fail.error.kind == ErrorKind::Auth && fail.status.is_none() => return Ok(SessionCheck::SignedOut),
            Err(fail) if fail.error.kind == ErrorKind::Auth => return Ok(SessionCheck::NotAccepted),
            Err(fail) => return Err(fail),
        };
        match body.get("logged_in").and_then(Value::as_bool) {
            Some(false) => Ok(SessionCheck::SignedOut),
            Some(true) => Account::read(&body).map(SessionCheck::SignedIn).ok_or_else(Fail::unexpected),
            None => Err(Fail::unexpected()),
        }
    }

    /// Reads the balance.
    pub fn credits(&self, session: &Session) -> Result<Credits, Error> {
        let read = self.http.get("/v1/credits/namespace/artcraft", session);
        read.and_then(|reply| Credits::read(&reply.body).ok_or_else(Fail::unexpected)).map_err(|fail| fail.error)
    }

    /// Ends the session on the server, trying more than once.
    pub fn end(&self, session: &Session) -> Result<(), Error> {
        self.retry(|| self.end_once(session))
    }

    /// Runs a call that is safe to repeat, up to three times. A pause the server asks for that would
    /// go past [`ALL_PAUSES`] ends the attempts.
    pub fn retry<T>(&self, mut call: impl FnMut() -> Result<T, Error>) -> Result<T, Error> {
        let mut usual = FIRST_PAUSE;
        let mut paused = Duration::ZERO;
        for _ in 1..ATTEMPTS {
            let error = match call() {
                Ok(value) => return Ok(value),
                Err(error) => error,
            };
            let pause = usual.max(Duration::from_secs(error.retry_after_secs.unwrap_or(0)));
            paused = paused.saturating_add(pause);
            if !error.may_pass() || paused > ALL_PAUSES {
                return Err(error);
            }
            self.clock.pause(pause, None);
            usual *= 2;
        }
        call()
    }

    /// One attempt to end the session. Ending a session that has already ended succeeds.
    pub fn end_once(&self, session: &Session) -> Result<(), Error> {
        if let Kind::CraftId(grant) = session.kind() {
            return self.http.craft_id().and_then(|craft_id| craft_id.end(&self.http, grant)).map_err(|fail| fail.error);
        }
        let Err(fail) = self.logout(session) else {
            return Ok(());
        };
        // Sign-out answers with a general error for a session the server cannot read. When the
        // check no longer accepts the session, nothing is left to end.
        let ended = fail.status.is_some() && matches!(self.check(session), Ok(SessionCheck::NotAccepted | SessionCheck::SignedOut));
        if ended { Ok(()) } else { Err(fail.error) }
    }

    fn logout(&self, session: &Session) -> Result<(), Fail> {
        self.http.post("/v1/logout", &json!({}), Some(session)).map(drop)
    }
}
