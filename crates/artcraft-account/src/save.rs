//! Saving a session in a store that may refuse, and putting the earlier value back when it does.
use crate::{
    account::Account,
    error::{Error, ErrorKind},
    session::{Session, hidden},
    store::{self, SavedSignIn, SignInStore, exclusively},
};

/// A session that was not saved.
pub(crate) struct NotSaved {
    pub error: Error,
    /// Set when the store could not be put back as it was.
    pub not_restored: Option<Lost>,
}

impl NotSaved {
    /// Nothing was written.
    pub fn untouched(error: Error) -> Self {
        Self { error, not_restored: None }
    }
}

/// A store that could not be put back.
pub(crate) struct Lost {
    pub error: Error,
    /// What it held before, unless it still gives that back.
    pub earlier: Option<Session>,
}

/// Saves `session` and returns the different one it replaced. Reads the store first and writes
/// nothing when that fails. No other app changes the store from that read until this returns, so
/// putting the earlier value back cannot remove a sign-in another app saved in between.
pub(crate) fn save(session: &Session, account: &Account, store: &dyn SignInStore) -> Result<Option<Session>, NotSaved> {
    let saved = exclusively(store, || {
        let earlier = store::read(store).map_err(NotSaved::untouched)?;
        let new = SavedSignIn::new(account.clone(), session.to_saved());
        Saving { new, store, earlier }.run()
    });
    saved.unwrap_or_else(|error| Err(NotSaved::untouched(error)))
}

struct Saving<'a> {
    new: SavedSignIn,
    store: &'a dyn SignInStore,
    earlier: Option<SavedSignIn>,
}

type Held = Result<Option<SavedSignIn>, Error>;

impl Saving<'_> {
    fn run(self) -> Result<Option<Session>, NotSaved> {
        let written = self.store.set(&self.new).map_err(|e| self.hide(e));
        let held = self.held();
        let error = match (&written, &held) {
            (Ok(()), Ok(now)) if self.is_new(now.as_ref()) => {
                return Ok(self.earlier().filter(|_| !self.is_new(self.earlier.as_ref())));
            }
            // A store made of several can save in one and read from another.
            (Ok(()), Ok(_)) => Error::new(ErrorKind::Storage, "another saved ArtCraft sign-in is in the way"),
            (Err(error), _) | (Ok(()), Err(error)) => error.clone(),
        };
        let undone = self.undo(written.is_ok(), held);
        Err(NotSaved { error, not_restored: undone.err() })
    }

    /// Puts the earlier value back unless the store shows that nothing of this save is left in it.
    /// A session that is neither the new nor the earlier one stays, when the store lets it be seen.
    fn undo(&self, wrote: bool, held: Held) -> Result<(), Lost> {
        let held = held.or_else(|_| self.held());
        let touched = match &held {
            Ok(now) if self.is_earlier(now.as_ref()) => wrote,
            Ok(Some(now)) => self.is_new(Some(now)),
            // The earlier value is gone, or nobody can look.
            Ok(None) | Err(_) => true,
        };
        let (put_back, held) = if touched { (self.put_back(wrote), self.held()) } else { (Ok(()), held) };
        let as_before = matches!(&held, Ok(now) if self.is_earlier(now.as_ref()));
        let lost = match &held {
            Ok(now) => self.is_new(now.as_ref()) || (self.earlier.is_some() && !as_before),
            // The store does not let anyone look, so its own answer counts.
            Err(_) => false,
        };
        let error = match put_back {
            Err(error) => error,
            Ok(()) if lost => Error::new(ErrorKind::Storage, "the ArtCraft sign-in saved before could not be put back"),
            Ok(()) => return Ok(()),
        };
        Err(Lost { error, earlier: self.earlier().filter(|_| !as_before) })
    }

    fn put_back(&self, wrote: bool) -> Result<(), Error> {
        // A store made of several writes to the first place that accepts and deletes from all, so
        // only a delete reaches a copy in another place.
        let cleared = if wrote || self.earlier.is_none() { self.store.delete().map_err(|e| self.hide(e)) } else { Ok(()) };
        if let Some(earlier) = &self.earlier {
            // A place that is only read, such as an environment variable, still gives it back.
            let there = wrote && matches!(self.held(), Ok(now) if self.is_earlier(now.as_ref()));
            if !there {
                self.store.set(earlier).map_err(|e| self.hide(e))?;
            }
        }
        cleared
    }

    fn held(&self) -> Held {
        store::read(self.store)
    }

    fn earlier(&self) -> Option<Session> {
        Session::read(self.earlier.as_ref()?.session.expose())
    }

    fn is_new(&self, value: Option<&SavedSignIn>) -> bool {
        value.is_some_and(|v| v.session == self.new.session)
    }

    fn is_earlier(&self, value: Option<&SavedSignIn>) -> bool {
        value.map(|v| &v.session) == self.earlier.as_ref().map(|e| &e.session)
    }

    /// A store writes its own message, which could repeat either value.
    fn hide(&self, error: Error) -> Error {
        let error = hidden(error, &self.new.session);
        match &self.earlier {
            Some(earlier) => hidden(error, &earlier.session),
            None => error,
        }
    }
}
