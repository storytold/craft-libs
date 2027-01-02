//! A session and whose it is, asked again when the last answer is old.
use crate::{
    account::{Account, SessionCheck},
    error::{Error, ErrorKind},
    service::Core,
    session::Session,
};
use std::{
    sync::{Arc, Mutex, PoisonError},
    time::{Duration, SystemTime},
};

/// A session check older than this is made again before the next request that needs one.
const CHECK_AGE: Duration = Duration::from_secs(60);

pub(crate) struct Signed {
    pub core: Arc<Core>,
    pub session: Session,
    checked: Mutex<Option<Checked>>,
}

/// Who the session belonged to, and when that was asked. No account means that it had ended.
struct Checked {
    account: Option<Account>,
    at: Duration,
    /// The same moment by the calendar. The other clock can stand still while the computer sleeps.
    date: SystemTime,
}

impl Checked {
    fn is_recent(&self, now: Duration, date: SystemTime) -> bool {
        now.saturating_sub(self.at) <= CHECK_AGE && date.duration_since(self.date).is_ok_and(|age| age <= CHECK_AGE)
    }
}

impl Signed {
    pub fn new(core: Arc<Core>, session: Session) -> Self {
        Self { core, session, checked: Mutex::new(None) }
    }

    /// Asks the server whose session it is. A list alone does not say whether the session still
    /// works, so this comes first.
    pub fn check(&self) -> Result<Account, Error> {
        let (at, date) = (self.core.clock.now(), self.core.clock.date());
        let found = match self.core.check(&self.session).map_err(|fail| fail.error)? {
            SessionCheck::SignedIn(account) => Some(account),
            SessionCheck::SignedOut | SessionCheck::NotAccepted => None,
        };
        let mut known = self.checked.lock().unwrap_or_else(PoisonError::into_inner);
        // Checks run side by side, and the answer to an earlier one can come last. An ended session
        // does not come back, so its end counts from now on, whenever that check began, and stands
        // against a check of the same moment.
        let at = if found.is_some() { at } else { self.core.clock.now() };
        if known.as_ref().is_none_or(|last| last.at < at || (last.at == at && last.account.is_some())) {
            *known = Some(Checked { account: found.clone(), at, date });
        }
        drop(known);
        found.ok_or_else(|| Error::new(ErrorKind::Auth, "the ArtCraft sign-in has ended"))
    }

    /// The account of the last check, or of a new one when that is too old or the session had ended.
    pub fn account(&self) -> Result<Account, Error> {
        let (now, date) = (self.core.clock.now(), self.core.clock.date());
        let known = self.checked.lock().unwrap_or_else(PoisonError::into_inner);
        let recent = known.as_ref().filter(|last| last.is_recent(now, date)).and_then(|last| last.account.clone());
        drop(known);
        recent.map_or_else(|| self.check(), Ok)
    }
}

/// The session belongs to another account than the one the call is about.
pub(crate) fn other_account() -> Error {
    Error::new(ErrorKind::OtherAccount, "the ArtCraft account has changed")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_check_is_old_when_either_clock_says_so() {
        let account = Some(Account::new("user_1", "mira"));
        let (at, date) = (Duration::from_secs(100), SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000));
        let last = Checked { account, at, date };
        let over = CHECK_AGE + Duration::from_secs(1);
        assert!(last.is_recent(at + CHECK_AGE, date + CHECK_AGE));
        assert!(!last.is_recent(at + over, date));
        assert!(!last.is_recent(at, date + over), "the computer slept");
        assert!(!last.is_recent(at, date - over), "the calendar was set back");
    }
}
