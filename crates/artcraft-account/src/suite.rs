//! The sign-in in the suite's shared account store: the list every Craft app reads and the
//! operating system's keychain.
use crate::{
    account::Account,
    config::SERVICE,
    error::{Error, ErrorKind},
    store::{SavedSignIn, SignInStore},
};
use craft_suite_account::{Keychain, NewAccount, Shared, Store, TokenStore, accounts};
use std::fs::{File, OpenOptions, TryLockError};
use std::time::{Duration, Instant, SystemTime};

/// The file in the suite folder that is locked while an ArtCraft sign-in changes. The account
/// store's own lock covers one call to it; a sign-in takes several.
const LOCK_FILE: &str = "artcraft-sign-in.lock";
/// How long to wait for another app's change. The keychain can ask the person during one.
const LOCK_WAIT: Duration = Duration::from_secs(30);
const LOCK_POLL: Duration = Duration::from_millis(20);

/// The ArtCraft sign-in every Craft app shares.
///
/// It is an account of the ArtCraft service in [`craft_suite_account::Store`], which keeps the account
/// each service uses. The accounts of other services, such as cloud storage, stay as they are.
/// One ArtCraft account is kept: saving another removes the one before.
///
/// It holds the sign-in of the ArtCraft service whatever [`crate::AccountConfig::base`] says. An app
/// that talks to a test server needs both another folder ([`Store::at`]) and another token store, such
/// as [`craft_suite_account::Memory`]. With the person's own store it would send their session there.
#[derive(Debug)]
pub struct SuiteStore<S: TokenStore = Keychain> {
    accounts: Store<S>,
    lock_wait: Duration,
}

impl SuiteStore<Keychain> {
    /// The suite folder of this computer and its keychain.
    pub fn open() -> Self {
        Self::new(Store::open())
    }
}

impl<S: TokenStore> SuiteStore<S> {
    /// A sign-in in the account store given.
    pub fn new(accounts: Store<S>) -> Self {
        Self { accounts, lock_wait: LOCK_WAIT }
    }

    /// Whether this computer can keep a sign-in, so an app can say why before one starts.
    ///
    /// # Errors
    /// Why not: there is no keychain here, or this process keeps no shared account. The message
    /// holds no session.
    pub fn usable(&self) -> Result<(), Error> {
        self.accounts.usable().map_err(refused)
    }

    /// The suite folder, when this process keeps one.
    #[cfg(feature = "generate")]
    pub(crate) fn dir(&self) -> Option<&std::path::Path> {
        self.accounts.dir()
    }

    /// The handles of the ArtCraft accounts on the list. There is one, unless a change was cut short.
    fn handles(&self) -> Result<Vec<String>, Error> {
        let list = self.accounts.accounts().map_err(refused)?;
        let here = list.accounts.into_iter().filter(|account| accounts::normalise(&account.service) == SERVICE);
        Ok(here.map(|account| account.id).collect())
    }

    /// Removes the ArtCraft accounts other than `kept`. Tries each, and returns the first error.
    fn discard_except(&self, kept: Option<&str>) -> Result<(), Error> {
        let mut result = Ok(());
        for id in self.handles()?.iter().filter(|id| Some(id.as_str()) != kept) {
            result = result.and(self.accounts.discard(id).map_err(refused));
        }
        result
    }

    /// Takes the lock, waiting for a change another app makes.
    fn lock(&self) -> Result<File, Error> {
        let dir = self.accounts.dir().ok_or_else(|| refused(craft_suite_account::Error::Isolated))?;
        let unlockable = |error: std::io::Error| Error::new(ErrorKind::Storage, format!("couldn't lock the ArtCraft sign-in ({error})"));
        std::fs::create_dir_all(dir).map_err(unlockable)?;
        let file = OpenOptions::new().read(true).write(true).create(true).truncate(false).open(dir.join(LOCK_FILE)).map_err(unlockable)?;
        let start = Instant::now();
        loop {
            match file.try_lock() {
                Ok(()) => return Ok(file),
                Err(TryLockError::WouldBlock) if start.elapsed() < self.lock_wait => std::thread::sleep(LOCK_POLL),
                Err(TryLockError::WouldBlock) => {
                    return Err(Error::new(ErrorKind::Storage, "another app is changing the ArtCraft sign-in"));
                }
                Err(TryLockError::Error(error)) => return Err(unlockable(error)),
            }
        }
    }
}

impl<S: TokenStore> SignInStore for SuiteStore<S> {
    /// Also an error on a computer that cannot keep a sign-in: see [`SuiteStore::usable`].
    fn get(&self) -> Result<Option<SavedSignIn>, Error> {
        self.usable()?;
        let read = || self.accounts.shared_for_service(SERVICE).map_err(refused);
        // The entry on the list is wrong for good, or what the keychain holds is not a session.
        // Otherwise the keychain refused for now, and it can ask the person a second time here.
        let damaged =
            |account: &accounts::Account| accounts::validate_target(account).is_err() || matches!(self.accounts.has_token(&account.id), Ok(false));
        match read()? {
            Shared::Unreadable { account, why } if !damaged(&account) => Err(Error::new(ErrorKind::Storage, why)),
            // Another app may have removed or replaced the session after the read was refused, and
            // that looks the same. Only damage is still there when it is read again.
            Shared::Unreadable { .. } => match read()? {
                Shared::Unreadable { account, why } => Err(Error::new(if damaged(&account) { ErrorKind::Damaged } else { ErrorKind::Storage }, why)),
                now => Ok(signed_in(now)),
            },
            now => Ok(signed_in(now)),
        }
    }

    fn set(&self, saved: &SavedSignIn) -> Result<(), Error> {
        let new = NewAccount {
            service: SERVICE.to_owned(),
            user: saved.account.id.clone(),
            display: saved.account.username.clone(),
            ..NewAccount::default()
        };
        let id = accounts::handle(SERVICE, &new.user);
        let listed = self.accounts.accounts().map_err(refused)?.get(&id).is_some();
        if let Err(error) = self.accounts.sign_in_for_service(&new, &saved.session, now()) {
            // The session goes into the keychain before the list is written. With no entry on the
            // list, no later call would find the session to remove it. After a refusal of the
            // keychain the list was not written, so an entry that is there by now comes from a
            // program that does not take this store's lock, and it keeps its session.
            let refused_it = matches!(error, craft_suite_account::Error::Keychain(_));
            let others = refused_it && self.accounts.accounts().is_ok_and(|list| list.get(&id).is_some());
            if !listed
                && !others
                && let Err(left) = self.accounts.forget(&id)
                && !refused_it
            {
                let message = format!("{error}; the session may still be in the keychain ({left})");
                return Err(Error::new(ErrorKind::Storage, message));
            }
            return Err(refused(error));
        }
        self.discard_except(Some(&id))
    }

    fn delete(&self) -> Result<(), Error> {
        self.discard_except(None)
    }

    /// Waits up to 30 seconds for a change another app makes.
    fn exclusive(&self, work: &mut dyn FnMut()) -> Result<(), Error> {
        let lock = self.lock()?;
        work();
        // Closing the file releases it too, also after a panic.
        let _ = lock.unlock();
        Ok(())
    }
}

fn signed_in(read: Shared) -> Option<SavedSignIn> {
    match read {
        Shared::Session { account, token } => Some(SavedSignIn::new(Account::new(account.user, account.display), token)),
        Shared::None | Shared::Unreadable { .. } => None,
    }
}

fn refused(error: craft_suite_account::Error) -> Error {
    Error::new(ErrorKind::Storage, error.to_string())
}

/// Unix seconds, for the list's own times.
fn now() -> i64 {
    let since = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap_or_default();
    i64::try_from(since.as_secs()).unwrap_or(i64::MAX)
}

#[cfg(test)]
mod tests;
