//! Where the one ArtCraft sign-in is kept.
use crate::{
    account::Account,
    craft_id::{SignInWay, is_saved_form},
    error::{Error, ErrorKind},
};
use craft_suite_account::Secret;

/// A sign-in as a store keeps it.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct SavedSignIn {
    /// Whose session it is, for a name to show without asking the server.
    pub account: Account,
    /// The session. It works as the whole account.
    pub session: Secret,
}

impl SavedSignIn {
    /// For a store that reads one back.
    pub fn new(account: Account, session: Secret) -> Self {
        Self { account, session }
    }

    /// The way the person signed in, which the session itself says.
    pub fn way(&self) -> SignInWay {
        if is_saved_form(self.session.expose()) { SignInWay::CraftId } else { SignInWay::Website }
    }
}

/// Keeps one ArtCraft sign-in. [`crate::SuiteStore`] is the one the Craft apps share.
///
/// This crate changes a store only inside [`Self::exclusive`]. It does not pass on the message of a
/// failed read, and takes the sessions it knows out of the message of a failed write.
pub trait SignInStore {
    /// The saved sign-in, or `None` when nobody is signed in.
    ///
    /// # Errors
    /// The store cannot be read, or cannot keep a sign-in. [`ErrorKind::Damaged`] is only for a
    /// value that [`Self::delete`] should remove.
    fn get(&self) -> Result<Option<SavedSignIn>, Error>;

    /// Saves a sign-in in place of any other.
    ///
    /// # Errors
    /// It was not saved, or an older one could not be removed.
    fn set(&self, saved: &SavedSignIn) -> Result<(), Error>;

    /// Removes the sign-in. Succeeds when there is none.
    ///
    /// # Errors
    /// It could not be removed.
    fn delete(&self) -> Result<(), Error>;

    /// Runs `work` once, while no other app and no other thread can change the sign-in through this
    /// method. `work` calls the other methods of this store.
    ///
    /// # Errors
    /// `work` did not run.
    fn exclusive(&self, work: &mut dyn FnMut()) -> Result<(), Error>;
}

/// Runs `work` in [`SignInStore::exclusive`] and gives back what it returned.
pub(crate) fn exclusively<T>(store: &dyn SignInStore, work: impl FnOnce() -> T) -> Result<T, Error> {
    let mut work = Some(work);
    let mut done = None;
    let ran = store.exclusive(&mut || {
        if let Some(work) = work.take() {
            done = Some(work());
        }
    });
    let kind = ran.err().map_or(ErrorKind::Internal, |error| error.kind);
    done.ok_or_else(|| Error::new(kind, "the saved ArtCraft sign-in could not be locked for a change"))
}

/// Reads the store. Its own message could repeat a session nobody here knows, so only the kind is kept.
pub(crate) fn read(store: &dyn SignInStore) -> Result<Option<SavedSignIn>, Error> {
    store.get().map_err(|error| Error::new(error.kind, "the saved ArtCraft sign-in could not be read"))
}
