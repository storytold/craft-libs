//! "Is this you?": an approved sign-in is saved, or ended on the server.
use crate::{
    account::Account,
    error::{Error, ErrorKind},
    save::{NotSaved, save},
    session::{self, StillOpen, Unsaved},
    store::SignInStore,
};
use std::fmt;

/// A sign-in that was saved.
#[derive(Debug)]
#[non_exhaustive]
pub struct Confirmed {
    pub account: Account,
    /// The session that was saved before and could not be ended. Tell the person and offer to try
    /// again.
    pub replaced: Option<StillOpen>,
}

/// The session could not be saved, so the person is not signed in with it. A sign-in that was
/// saved before is still there unless `not_restored` is set.
#[derive(Debug)]
#[non_exhaustive]
pub struct SaveFailed {
    pub error: Error,
    /// The new session could not be ended either.
    pub still_open: Option<StillOpen>,
    /// The store could not be put back as it was before.
    pub not_restored: Option<NotRestored>,
}

/// The store may hold the new session, the one saved before, another app's or none.
#[derive(Debug)]
#[non_exhaustive]
pub struct NotRestored {
    pub error: Error,
    /// The session that was saved before, when the store did not show that it still holds it. It was
    /// not ended, because the person may still be signed in with it. Ask before ending it. With
    /// `None`, only a copy of the new session may be left behind.
    pub earlier: Option<StillOpen>,
}

/// An approved sign-in that is not saved yet. Show the account and ask whether it is theirs.
///
/// Dropping it ends the session with one attempt and does not say when that fails, so call
/// [`Self::reject`] to find out. The attempt sends up to two requests, so it can block for twice the
/// request time limit: 40 seconds by default. Drop it away from the interface thread.
#[must_use = "dropping it signs the account out again"]
pub struct UnconfirmedSignIn {
    pub(crate) unsaved: Unsaved,
    pub(crate) account: Account,
}

impl fmt::Debug for UnconfirmedSignIn {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("UnconfirmedSignIn").field("account", &self.account).finish_non_exhaustive()
    }
}

impl UnconfirmedSignIn {
    /// The account to show.
    pub fn account(&self) -> &Account {
        &self.account
    }

    /// The person said yes: saves the session. A different session saved before, by this app or
    /// another, is replaced and then ended on the server.
    ///
    /// Check that [`crate::Session::load`] can read the store before the sign-in starts. When it
    /// cannot be read, nothing is saved. Ending a session blocks for as long as [`StillOpen::end`],
    /// also after the new one is saved. An app that quits during that can leave the replaced session
    /// open on the server until it expires.
    ///
    /// The whole change, a failed one that is put back included, is made inside
    /// [`SignInStore::exclusive`], so a sign-in another app saves at the same time is not lost. The
    /// requests to the server are sent outside it.
    ///
    /// A store made of several shows only its first session. An older one hidden behind that is not
    /// ended, and a failed save can remove it without saying so.
    ///
    /// # Errors
    /// The store could not be read or written, or gives back another sign-in than the one just
    /// saved. The store is put back as it was and the new session is ended on the server.
    pub fn confirm(self, store: &dyn SignInStore) -> Result<Confirmed, SaveFailed> {
        let core = self.unsaved.core();
        let saved = match self.unsaved.session() {
            Some(session) => save(session, &self.account, store),
            None => Err(NotSaved::untouched(Error::new(ErrorKind::Internal, "no session to save"))),
        };
        match saved {
            Ok(earlier) => {
                self.unsaved.keep();
                Ok(Confirmed { account: self.account, replaced: earlier.and_then(|earlier| session::end(core, earlier).err()) })
            }
            Err(failed) => Err(SaveFailed {
                error: failed.error,
                still_open: self.unsaved.end().err(),
                not_restored: failed.not_restored.map(|lost| NotRestored {
                    earlier: lost.earlier.map(|earlier| StillOpen::new(core, earlier, lost.error.clone())),
                    error: lost.error,
                }),
            }),
        }
    }

    /// The person said no, or closed the question: ends the session on the server. Blocks for as
    /// long as [`StillOpen::end`].
    ///
    /// # Errors
    /// The session, when it could not be ended.
    pub fn reject(self) -> Result<(), StillOpen> {
        self.unsaved.end()
    }
}
