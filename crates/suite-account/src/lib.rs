//! The Craft App Suite's shared account store: the suite's keychain.
//!
//! Somebody signs in once and every Craft App acts as them. Before this, each application kept its
//! own session file. Taken across the suite that meant a sign-in per application, a copy of a
//! bearer token on disk per application, and a separate place to revoke per application.
//!
//! The store has two halves, kept deliberately apart:
//!
//! * The list of accounts is a small JSON file in one suite-level folder ([`paths`]). It names who
//!   has signed in, at which deployment, and which account is current. It holds no credential.
//! * The token is in the operating system's keychain ([`store`]). Windows Credential Manager, the
//!   macOS Keychain, or the Secret Service.
//!
//! Nothing here is mandatory. An application asks [`Store::shared`] what the suite has to offer and
//! gets one of three answers: somebody is signed in, nobody is signed in, or there is an account on
//! file this process will not use. The second and third leave the application exactly as it was
//! before this crate existed, offering its own sign-in. A machine with no keychain, a locked
//! keychain, a missing folder and an empty suite all land on "nobody is signed in". A row whose
//! service is not `https://` or loopback `http://`, or whose handle no longer hashes from its
//! service and user, comes back as unreadable and without the token. None of them is an error that
//! stops an application starting.
//!
//! [`Store::discard`] clears the keychain entry and then the row, for a session this machine
//! should stop holding. [`Store::forget`] clears only the keychain entry, leaving the row for a
//! user interface to still show (and, say, offer "sign in again" on). Neither talks to the
//! deployment: ending the session there, so every machine the person left one on drops it too, is
//! a distinct operation that belongs to the provider adapter that knows how to ask the deployment
//! for that, per RFC-0025's "Cross-app lifecycle guarantees" (point 4: forgetting is local,
//! revoking is at the provider). A consumer that wants both calls its own revoke, then
//! [`Store::discard`].
//!
//! An application upgrading from its own session file calls [`migrate::adopt`] once at startup.
//!
//! ## One account in use per service
//!
//! A person can be signed in to several services at once, for example cloud storage and an image
//! service, and each service has its own account in use. An application that works with one service
//! calls [`Store::shared_for_service`], [`Store::sign_in_for_service`] and
//! [`Store::set_active_for_service`]. Those calls, and [`Store::discard`], leave every other
//! service on its account.
//!
//! [`Store::shared`], [`Store::sign_in`] and [`Store::set_active`] do not name a service. They share
//! one current account, which a sign-in or a switch made with them moves to its own service. They
//! also record that account as the one its service uses.
//!
//! The choices are an optional field of the accounts file. A build from before the field reads the
//! file and drops the field when it writes. A service with no recorded choice then uses the
//! current account when that is at the service, and its most recently used account otherwise. Every
//! change here keeps the rows in an order and with times that lead to the same account.
//!
//! ## A portable folder has its own sign-ins
//!
//! A portable folder ([`paths::PORTABLE_DIR`]), and a folder [`paths::ENV_VAR`] names, has its own
//! account list and its own keychain entries. Signing in, refreshing a token or signing out there
//! leaves the installed applications as they are, and the reverse, also for the same account. The
//! applications of one folder share its sign-ins.
//!
//! Earlier builds kept one entry per account for all folders. The first time a folder uses an account
//! that such a build signed in, the token is copied to the folder's own entry, on each computer the
//! folder is used on. The earlier entry stays, because the installed applications may be using it.
//! When they are not, nothing here removes it. The copy is the token that is in the earlier entry at
//! that moment: when the installed applications have signed in to the account again since, it is the
//! token of that sign-in. The copy is the same session at the deployment, so ending it there ends it
//! in both places.
//!
//! An earlier build and one with this rule in the same portable folder share the account list and not
//! the tokens: once the folder has its own entries, neither gets a token the other stores.
//!
//! ## Concurrent mutations and partial-failure recovery
//!
//! Several apps run at once against one account list and one keychain (RFC-0025's "Cross-app
//! lifecycle guarantees"). Every mutation of the accounts file ([`Store::sign_in`],
//! [`Store::sign_in_for_service`], [`Store::update_token`], [`Store::discard`],
//! [`Store::forget`], [`Store::set_active`], [`Store::set_active_for_service`], [`Store::touch`]) reads,
//! changes and writes it under one OS-level file lock (`lock::with_lock`), never an unlocked
//! read-modify-write. A pure read ([`Store::accounts`], [`Store::shared`],
//! [`Store::shared_for_service`]) does not take the lock; [`accounts::write`] already replaces the
//! file through a temporary file and a rename, so a reader never sees a half-written file, only
//! one write older than the latest. The one read that does take it is the first of an account whose
//! token still has to be copied to the folder's own entry.
//!
//! [`Store::sign_in`], [`Store::update_token`] and [`Store::discard`] change the keychain inside the
//! same lock hold as the list change it belongs with. The keychain is changed only after the list
//! has been read under the lock and the new list has been found small enough to write, so a call
//! refused for either reason leaves the earlier token in place. The keychain never takes this lock
//! itself. A [`TokenStore`] that called back into a `Store` over the same folder would wait for the
//! lock its own caller holds. [`Store::forget`] does the same, but it clears the token also when the
//! list cannot be read or written, or the lock file cannot be opened.
//!
//! Each operation's ordering is chosen so a crash, or another process winning a race, leaves a
//! state the next reader detects and repairs rather than a silent mismatch (guarantee 1):
//!
//! * [`Store::sign_in`] writes the keychain token first, the list second, under one lock hold. A
//!   crash in between, or a list write the disk refuses, leaves the new token with no row for it
//!   or with the account's earlier row. Harmless: the account's handle is a digest of the
//!   deployment and the subject, so the next sign-in for the same account overwrites that same
//!   entry rather than minting a new one. A concurrent [`Store::discard`] for the same handle runs
//!   either before the lock is taken or after it is released, so the row this call reports `Ok`
//!   for has its token in place the moment it lands.
//! * [`Store::discard`] writes the list's tombstone, removes the keychain entry and then takes the row
//!   off the list, under the same lock hold. A crash after the entry is removed, or a list write the
//!   disk refuses there, leaves a row on the list with no entry behind it; `shared()` already reads
//!   that as nobody signed in, and the next sign-in or discard for that account tidies the row up. The
//!   tombstone beside the row makes a refresh that was in flight stale, so it does not store a token
//!   for that row. A crash before the entry is removed leaves the session usable until its token
//!   expires.
//! * [`Store::forget`] writes the same tombstone, clears the keychain entry and then writes the list with
//!   the row at its next generation and without the tombstone. A crash in between leaves what one in
//!   [`Store::discard`] leaves, and calling either again finishes it.
//! * [`Store::update_token`] checks the account's generation once, unlocked, purely to reject an
//!   already-stale caller cheaply before it ever takes the lock. The keychain write itself
//!   happens only under the lock, in the generation re-check's own success arm, immediately
//!   before the row commits. A sign-in, a discard, or a discard followed by a re-add can land in
//!   the window the unlocked check left open. The re-check exists to catch exactly that, whoever
//!   won it. Either way, this call answers [`Error::StaleGeneration`] (or [`Error::Unknown`], for
//!   a handle never on this list at all; see "Cross-app lifecycle guarantees" point 2 and
//!   [`accounts::Accounts::locate`]) having never touched the keychain. There is never a stale
//!   token left in it to clean up or weigh against the winner's own. A crash between the write
//!   and the commit, both now inside one lock hold, leaves the list one generation behind a
//!   keychain token that is already the
//!   newer one; the next successful `update_token` against that same, still-current generation
//!   simply writes through it again.
//!
//! ```no_run
//! # fn main() -> Result<(), craft_suite_account::Error> {
//! use craft_suite_account::{Shared, Store};
//!
//! let store = Store::open();
//! match store.shared() {
//!     Shared::Session { account, token } => {
//!         // Use `token` as a bearer against `account.service`.
//!         let _ = (account, token);
//!     }
//!     // Offer this application's own sign-in, exactly as before.
//!     Shared::None => {}
//!     Shared::Unreadable { why, .. } => eprintln!("the shared sign-in could not be read: {why}"),
//! }
//! # Ok(()) }
//! ```

#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

pub mod accounts;
mod error;
mod lock;
pub mod migrate;
mod own_entries;
#[cfg(test)]
mod own_entries_tests;
pub mod paths;
#[cfg(test)]
mod race_hook;
#[cfg(test)]
mod race_tests;
mod secret;
#[cfg(test)]
mod service_tests;
pub mod store;

#[cfg(test)]
mod tests;

use std::path::{Path, PathBuf};

use accounts::Seen;
pub use accounts::{Account, Accounts};
pub use error::Error;
pub use migrate::Adopted;
use own_entries::OwnEntries;
pub use secret::Secret;
pub use store::{KEYCHAIN_SERVICE, Keychain, Memory, TokenStore};

/// What the suite store has to offer.
#[derive(Debug)]
pub enum Shared {
    /// Somebody is signed in and the token came back.
    Session { account: Account, token: Secret },
    /// Nobody is signed in here. Offer a sign-in.
    None,
    /// An account is on file and this process will not hand its token back: a locked keychain, a
    /// keychain this process may not reach, a service address it will not send a token to, or a
    /// row whose handle no longer matches its service and user.
    ///
    /// Offer a sign-in. Say why the shared one did not come through. Quietly showing a signed-out
    /// window would leave somebody wondering where their account went.
    Unreadable { account: Account, why: String },
}

/// A sign-in about to be recorded.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NewAccount {
    /// The deployment's base URL.
    pub service: String,
    /// The deployment's identifier for the account: the OIDC subject.
    pub user: String,
    pub display: String,
    pub email: Option<String>,
    /// Whether cloud storage is linked. Recorded for a user interface; the deployment is the
    /// authority and is asked again on each start.
    pub linked: bool,
}

/// The suite's account store.
pub struct Store<S: TokenStore = Keychain> {
    /// The suite folder. `None` when this process keeps nothing.
    dir: Option<PathBuf>,
    /// Whether the folder gets keychain entries of its own when it has none yet
    /// ([`paths::keeps_own_entries`]).
    starts_own_entries: bool,
    tokens: S,
    /// This store's own test-only pause point (see [`race_hook`]). One per instance, never
    /// shared across stores, so two tests racing their own stores in parallel can never answer
    /// each other's pause.
    #[cfg(test)]
    race_hook: race_hook::Hook,
}

impl Store<Keychain> {
    /// The real store: the suite folder for this platform and the platform's keychain.
    pub fn open() -> Store<Keychain> {
        Store::at(paths::resolve(&paths::Probe::default()).dir, Keychain)
    }
}

impl<S: TokenStore> Store<S> {
    /// A store over a given folder and token store. `None` keeps nothing.
    ///
    /// The folder decides whether its tokens are in keychain entries of its own, so a portable folder
    /// opened here and the same folder opened by [`Store::open`] have the same sign-ins. See
    /// [`paths::keeps_own_entries`].
    pub fn at(dir: Option<PathBuf>, tokens: S) -> Store<S> {
        Store::with_probe(dir, tokens, &paths::Probe::default())
    }

    /// [`Store::at`] with what [`paths::keeps_own_entries`] looks at.
    fn with_probe(dir: Option<PathBuf>, tokens: S, probe: &paths::Probe) -> Store<S> {
        Store {
            starts_own_entries: dir.as_deref().is_some_and(|dir| paths::keeps_own_entries(dir, probe)),
            dir,
            tokens,
            #[cfg(test)]
            race_hook: race_hook::Hook::new(),
        }
    }

    /// Arms this store's own test-only pause point, right before the lock is taken: in
    /// [`Store::update_token`], after its first, unlocked check, and in a sign-in. See
    /// [`race_hook`] for why the hook lives on the store rather than behind one shared slot.
    #[cfg(test)]
    pub(crate) fn arm_race_hook(&self) -> race_hook::Handle {
        self.race_hook.arm()
    }

    /// The suite folder, when there is one.
    pub fn dir(&self) -> Option<&Path> {
        self.dir.as_deref()
    }

    /// The accounts file, when there is one.
    pub fn path(&self) -> Option<PathBuf> {
        self.dir.as_deref().map(paths::file)
    }

    /// Whether this store can hold a session. It needs a folder. The machine needs a keychain.
    ///
    /// Checked before a sign-in and before a migration. Neither then half-completes.
    pub fn usable(&self) -> Result<(), Error> {
        let _ = self.dir.as_deref().ok_or(Error::Isolated)?;
        self.tokens.available().map_err(Error::Keychain)
    }

    /// Whether a readable token is stored for this account handle. An entry whose bytes are not a
    /// token answers `false`. A keychain that is locked or refuses the read is an error.
    ///
    /// In a folder with its own entries, `true` can also mean a token that is only in the entry earlier
    /// builds used and is not copied to the folder's own entry yet. The installed applications still
    /// write and remove that entry.
    ///
    /// Checked against isolation first, the same as every call that reaches the keychain. An
    /// isolated store answers [`Error::Isolated`] here too, before any keychain read.
    pub fn has_token(&self, id: &str) -> Result<bool, Error> {
        let dir = self.dir.as_deref().ok_or(Error::Isolated)?;
        let Some(own) = self.own_entries(dir, || self.accounts())? else { return self.tokens.holds_token(id).map_err(Error::Keychain) };
        match self.own_entry_holds_token(&own.user(id)).map_err(Error::Keychain)? {
            Some(holds) => Ok(holds),
            None if own.is_from_earlier_build(id) => self.tokens.holds_token(id).map_err(Error::Keychain),
            None => Ok(false),
        }
    }

    /// Whether the folder's own entry `user` holds a token, or `None` when there is no such entry.
    fn own_entry_holds_token(&self, user: &str) -> Result<Option<bool>, String> {
        match self.tokens.get(user) {
            Ok(entry) => Ok(entry.map(|token| token != own_entries::cleared())),
            // Not a token, or a refused read. This tells the two apart. A keychain that answers now
            // can hold the note that there is no token.
            Err(_) if !self.tokens.holds_token(user)? => Ok(Some(false)),
            Err(_) => Ok(Some(self.tokens.get(user)?.is_some_and(|token| token != own_entries::cleared()))),
        }
    }

    /// Whether the entry this folder uses for `account` holds a token. A folder with its own entries
    /// first copies a token that is only in the entry an earlier build used, and a copy that fails is
    /// an error. [`Store::has_token`] answers `true` for such a token without copying it.
    pub(crate) fn keeps_token(&self, account: &Account) -> Result<bool, Error> {
        let dir = self.dir.as_deref().ok_or(Error::Isolated)?;
        let id = &account.id;
        let Some(own) = self.own_entries(dir, || self.accounts())? else { return self.tokens.holds_token(id).map_err(Error::Keychain) };
        if let Some(holds) = self.own_entry_holds_token(&own.user(id)).map_err(Error::Keychain)? {
            return Ok(holds);
        }
        if !own.is_from_earlier_build(id) {
            return Ok(false);
        }
        match self.tokens.get(id) {
            Ok(None) => Ok(false),
            Ok(found) => Ok(self.take_over(dir, account, found)?.is_some()),
            // An entry whose bytes are not a token has none to copy.
            Err(_) if !self.tokens.holds_token(id).map_err(Error::Keychain)? => Ok(false),
            Err(why) => Err(Error::Keychain(why)),
        }
    }

    /// The row of an account whose token [`Store::keeps_token`] has found, for a caller that gives up its
    /// own copy of the session next. `found` is the row the token was looked up for. `None` when the
    /// account has been signed out since.
    ///
    /// The list is read under the accounts lock, so no sign-out is part way through it. A row that a
    /// sign-out or [`Store::forget`] left is [`Error::StaleGeneration`] when its token is gone. Where
    /// there can be no lock, as on a write-protected folder, no sign-out can run either, and the list is
    /// read without it.
    pub(crate) fn kept(&self, found: &Account) -> Result<Option<Account>, Error> {
        let id = found.id.as_str();
        let path = self.path().ok_or(Error::Isolated)?;
        let row = || {
            let list = accounts::read(&path)?;
            let settled = list.settled(id);
            // Only a sign-out that was cut short and `forget` take the token and leave the row. The first
            // leaves a tombstone, and the second another generation. The keychain is not asked with the
            // lock held for any other account.
            if let Some(account) = &settled
                && (list.is_leaving(id) || account.generation != found.generation)
                && !self.has_token(id)?
            {
                return Err(Error::StaleGeneration { id: id.to_owned(), expected: found.generation, current: list.seen(id).reached() });
            }
            Ok(settled)
        };
        lock::with_lock_or(&path, row, |_| row())
    }

    /// The keychain entries of this folder's own, or `None` when it uses the ones the installed
    /// applications share. A folder that is to get its own and has none yet answers with a new id
    /// that is not on disk; only then is `list` read, for the accounts that are there already.
    fn own_entries(&self, dir: &Path, list: impl FnOnce() -> Result<Accounts, Error>) -> Result<Option<OwnEntries>, Error> {
        match OwnEntries::read(dir)? {
            Some(own) => Ok(Some(own)),
            None if self.starts_own_entries => Ok(Some(OwnEntries::new(&list()?)?)),
            None => Ok(None),
        }
    }

    /// The token of a row on the list.
    fn token(&self, account: &Account) -> Result<Option<Secret>, String> {
        let dir = self.dir.as_deref().ok_or_else(|| Error::Isolated.to_string())?;
        let own = self.own_entries(dir, || self.accounts()).map_err(|e| e.to_string())?;
        let Some(own) = own else { return self.tokens.get(&account.id) };
        if let Some(token) = self.tokens.get(&own.user(&account.id))? {
            return Ok(Some(token).filter(|token| *token != own_entries::cleared()));
        }
        if !own.is_from_earlier_build(&account.id) {
            return Ok(None);
        }
        // Read before the lock is taken, so that a keychain that asks the person about the entry asks
        // with no other application waiting.
        let token = self.tokens.get(&account.id)?;
        match self.take_over(dir, account, token.clone()) {
            Ok(token) => Ok(token),
            Err(e) => {
                // Nobody is signed out because the copy failed. The next read tries again. With no
                // earlier token nobody is signed in, also in a folder that can't be written.
                log::warn!("a sign-in could not be copied to this folder's own keychain entry: {e}");
                Ok(token)
            }
        }
    }

    /// Copies the token an earlier build stored for `account` to this folder's own entry, and answers
    /// with the account's token. `found` is what the earlier entry held when the account was read. That
    /// entry stays, since the installed applications may use it.
    ///
    /// When there was none, the folder's own entry says so. The folder then never takes a token that
    /// the installed applications put there later.
    fn take_over(&self, dir: &Path, account: &Account, found: Option<Secret>) -> Result<Option<Secret>, Error> {
        let path = paths::file(dir);
        let id = &account.id;
        lock::with_lock(&path, || {
            let list = accounts::read(&path)?;
            // Signed out since the caller read the list.
            let Some(now) = list.get(id) else { return Ok(None) };
            let Some(mut own) = self.own_entries(dir, || Ok(list.clone()))? else { return Ok(found) };
            let user = own.user(id);
            // Another application of this folder was first.
            if let Some(token) = self.tokens.get(&user).map_err(Error::Keychain)? {
                return Ok(Some(token).filter(|token| *token != own_entries::cleared()));
            }
            if !own.is_from_earlier_build(id) {
                return Ok(None);
            }
            // An earlier build has changed the token since.
            let token = if now.generation == account.generation { found } else { self.tokens.get(id).map_err(Error::Keychain)? };
            own.save_new(dir)?;
            self.tokens.put(&user, token.as_ref().unwrap_or(&own_entries::cleared())).map_err(Error::Keychain)?;
            Ok(token)
        })
    }

    /// Stores an account's token. Called with the accounts lock held. `before` is the list as it was
    /// read under the lock.
    fn put_token(&self, dir: &Path, before: &Accounts, id: &str, token: &Secret) -> Result<(), Error> {
        let Some(mut own) = self.own_entries(dir, || Ok(before.clone()))? else { return self.tokens.put(id, token).map_err(Error::Keychain) };
        own.save_new(dir)?;
        self.tokens.put(&own.user(id), token).map_err(Error::Keychain)
    }

    /// Every account on file. An isolated store has none.
    ///
    /// An account whose sign-out is under way, or was cut short, is at the generation it had before.
    /// That is the one the list goes back to when the keychain refuses the sign-out, and the only one a
    /// refresh then goes through with. See [`Store::discard`].
    pub fn accounts(&self) -> Result<Accounts, Error> {
        let Some(path) = self.path() else { return Ok(Accounts::default()) };
        let mut list = accounts::read(&path)?;
        list.settle_removals();
        Ok(list)
    }

    /// What the suite has to offer. Never fails: absence of every kind is [`Shared::None`].
    ///
    /// This is the call an application makes at startup. The answer decides whether it offers its
    /// own sign-in.
    pub fn shared(&self) -> Shared {
        match self.accounts() {
            Ok(list) => self.offer(list.current()),
            Err(Error::Isolated) => Shared::None,
            Err(e) => {
                log::warn!("the suite account list could not be read: {e}");
                Shared::None
            }
        }
    }

    /// What the suite has to offer for one service: the account that service uses (see
    /// [`accounts::Accounts::current_for_service`]), never an account at another service.
    ///
    /// An account list that is there and cannot be read is an error here, where [`Store::shared`]
    /// answers [`Shared::None`]. A user interface can then say so, since a sign-in would be refused
    /// for the same reason. A service address no token may be sent to is
    /// [`Error::InvalidAccount`]. An isolated store has nothing to offer.
    pub fn shared_for_service(&self, service: &str) -> Result<Shared, Error> {
        accounts::validate_service(service)?;
        Ok(self.offer(self.accounts()?.current_for_service(service)))
    }

    /// The answer for one account on the list, with its token when this process may hand it back.
    fn offer(&self, account: Option<&Account>) -> Shared {
        let Some(account) = account.cloned() else { return Shared::None };
        // The row comes from a plain JSON file. Nothing in `accounts::read` checks the address or
        // that `id` still hashes from `service` and `user`. A caller that presents the token to
        // `account.service` would otherwise send it wherever that file names, including a plain
        // `http://` host, or a host left after `service` was edited in place. Refuse here, before
        // the keychain is even read, so the token never leaves this function for a row like that.
        if let Err(why) = accounts::validate_target(&account) {
            return Shared::Unreadable { account, why };
        }
        match self.token(&account) {
            Ok(Some(token)) => Shared::Session { account, token },
            // On file with no entry behind it. Somebody deleted the entry, or a sign-out got half
            // way. Either way nobody is signed in. The next sign-in tidies the row up.
            Ok(None) => Shared::None,
            Err(why) => Shared::Unreadable { account, why },
        }
    }

    /// Records a sign-in: the token into the keychain, then the account onto the list, both inside
    /// one locked read-change-write (see the module docs, "Concurrent mutations and
    /// partial-failure recovery").
    ///
    /// A list that cannot be read, or that would be too large to write, refuses the sign-in before
    /// the keychain is changed. The token an earlier sign-in stored then stays as it was. An earlier
    /// entry whose bytes are not a token does not refuse the sign-in, which replaces it.
    ///
    /// The token goes first. A list write the disk refuses then leaves the previous list intact and
    /// the new token in the keychain. The next sign-in for the same account overwrites that entry,
    /// because the handle is a digest of the deployment and the subject. Nothing fresh is minted
    /// each time. The other order would leave an account on the list with no token behind it.
    ///
    /// The account becomes the one its service uses and also the one [`Store::shared`] answers
    /// with, whichever service that was before. [`Store::sign_in_for_service`] leaves an
    /// application that calls [`Store::shared`] at the service it was using.
    pub fn sign_in(&self, new: &NewAccount, token: &Secret, now: i64) -> Result<Account, Error> {
        self.record_sign_in(new, token, now, Accounts::put, None)
    }

    /// Records a sign-in for one service only: [`Store::sign_in`], with every other service left
    /// on its account.
    ///
    /// [`Store::shared`] answers with the new account only when the current account is on the list
    /// at the same service, also after [`Store::forget`] cleared its token, or when the current
    /// account was this one before a [`Store::discard`]. Otherwise, when nobody was signed in,
    /// [`Store::shared`] goes on saying so, and [`Store::shared_for_service`] has the new account.
    ///
    /// Refuses a service address no token may be sent to, and an empty user, with
    /// [`Error::InvalidAccount`].
    pub fn sign_in_for_service(&self, new: &NewAccount, token: &Secret, now: i64) -> Result<Account, Error> {
        accounts::validate_service(&new.service)?;
        if new.user.trim().is_empty() {
            return Err(Error::InvalidAccount("the sign-in does not say whose account it is".to_owned()));
        }
        self.record_sign_in(new, token, now, Accounts::put_for_service, None)
    }

    /// [`Store::sign_in`] to an account the caller found no row for. `seen` is what the list said about
    /// it then. Anything that has changed the account since makes it [`Error::StaleGeneration`], and
    /// nothing is written.
    pub(crate) fn sign_in_unlisted(&self, new: &NewAccount, seen: Seen, token: &Secret, now: i64) -> Result<Account, Error> {
        self.record_sign_in(new, token, now, Accounts::put, Some(seen))
    }

    /// Signs in again to the account whose row `left` a sign-out that was cut short left on the list.
    /// The row's details and the accounts in use stay. `seen` is as in [`Store::sign_in_unlisted`].
    pub(crate) fn sign_in_again(&self, left: &Account, seen: Seen, token: &Secret, now: i64) -> Result<Account, Error> {
        let new = NewAccount {
            service: left.service.clone(),
            user: left.user.clone(),
            display: left.display.clone(),
            email: left.email.clone(),
            linked: left.linked,
        };
        self.record_sign_in(&new, token, now, Accounts::put_back, Some(seen))
    }

    /// The shared part of the sign-ins. `put` adds the row and picks what it becomes current for.
    /// `seen` is what the list still has to say about the account ([`Store::sign_in_unlisted`]).
    fn record_sign_in(
        &self,
        new: &NewAccount,
        token: &Secret,
        now: i64,
        put: fn(&mut Accounts, Account),
        seen: Option<Seen>,
    ) -> Result<Account, Error> {
        self.usable()?;
        let dir = self.dir.as_deref().ok_or(Error::Isolated)?;
        let path = paths::file(dir);
        let service = accounts::normalise(&new.service);
        let id = accounts::handle(&service, &new.user);
        // A keychain that asks the person about this entry shows its question here, with no lock
        // held. Other applications then do not wait for the answer. An entry whose bytes are not a
        // token passes, and the write below replaces it. A folder with its own entries never asks
        // about the one the installed applications share.
        let user = self.own_entries(dir, || Ok(Accounts::default()))?.map_or_else(|| id.clone(), |own| own.user(&id));
        self.tokens.holds_token(&user).map_err(Error::Keychain)?;

        // Test only: holds here, right before the lock, so a test can change the list or run a
        // competing call to completion after this one has started (see `race_hook`).
        #[cfg(test)]
        self.race_hook.pause();

        lock::with_lock(&path, || {
            let before = accounts::read(&path)?;
            let mut list = before.clone();
            let current = list.seen(&id);
            if let Some(seen) = seen
                && seen != current
            {
                return Err(Error::StaleGeneration { id: id.clone(), expected: seen.reached(), current: current.reached() });
            }
            let existing = list.get(&id).cloned();
            // In a full list, `forget` or a sign-out that was cut short can have left the row without its time.
            let added = existing.as_ref().map(|a| a.added).filter(|&added| added != 0).unwrap_or(now);
            // A fresh generation, continuing past whatever this handle last reached, whether that
            // was an active row (a sign-in replacing it) or a tombstone (a removal, per RFC-0025
            // lifecycle guarantee 2: generations are monotonic across removal and re-add, never
            // restarting at 0), or both after a sign-out that was cut short. Either way a write made
            // against the generation this handle held a moment ago is now stale. See
            // [`Account::generation`].
            let last = existing.as_ref().map(|a| a.generation).max(list.tombstone_generation(&id));
            let generation = match last {
                Some(generation) => generation.checked_add(1).ok_or_else(|| Error::GenerationExhausted(id.clone()))?,
                None => 0,
            };
            let account = Account {
                id: id.clone(),
                service: service.clone(),
                user: new.user.clone(),
                display: new.display.clone(),
                email: new.email.clone(),
                added,
                last_used: now,
                linked: new.linked,
                generation,
            };
            put(&mut list, account);
            // Everything that can refuse the list has run before the keychain is touched. The token
            // an earlier sign-in stored is then replaced only when the list is about to be written.
            let json = accounts::encode(&path, &list)?;
            self.put_token(dir, &before, &id, token)?;
            accounts::write_encoded(&path, &json)?;
            list.get(&id).cloned().ok_or(Error::Unknown(id))
        })
    }

    /// Writes a refreshed token back, honouring the account's generation.
    ///
    /// Updates this account's row in place. It never changes which account is active, overall or
    /// at its service. A refresh runs in the background for whichever account needs one, including
    /// one the person did not select. It must never steal the selection away from the account they
    /// actually picked. `now` becomes the row's `last_used` only when the account is the one its
    /// service uses.
    ///
    /// `expected_generation` is the generation the caller last read the account at. A sign-in or a
    /// removal bumps the generation (see [`Account::generation`]); a refresh that was already in
    /// flight when one of those landed is then refused rather than silently overwriting something
    /// newer, per RFC-0025's "Cross-app lifecycle guarantees" (point 2: removal wins over refresh).
    /// An account that was removed answers [`Error::StaleGeneration`] holding the tombstone's
    /// generation, never [`Error::Unknown`] and never a silent recreation; only a handle that has
    /// never been on this list at all is `Unknown`. See [`accounts::Accounts::locate`].
    ///
    /// A row that [`accounts::validate_target`] refuses answers [`Error::InvalidAccount`], and nothing
    /// is written: [`Store::shared`] would never hand out a token stored for it.
    ///
    /// Checked twice. The keychain is written only once, inside the lock, after the second check
    /// passes.
    ///
    /// The first check, unlocked, is a fast rejection only. A caller already stale when it calls
    /// at all never even takes the lock. It writes nothing. The second check, under the accounts
    /// lock, is what the keychain write is actually conditioned on: `self.tokens.put` runs only
    /// in that check's own success arm, right before the row commits, both inside the one lock
    /// hold. A sign-in or a discard for the same handle can land in the window between the two
    /// checks. The second check exists to catch exactly that. By the time it runs, this call
    /// still has not touched the keychain at all. Every losing path, a newer sign-in, a discard,
    /// a discard followed by a re-add, answers [`Error::StaleGeneration`] (or [`Error::Unknown`])
    /// having written nothing. No stale token is ever left in the keychain for a cleanup step to
    /// weigh against a winner's. See the module docs ("Concurrent mutations and partial-failure
    /// recovery").
    pub fn update_token(&self, id: &str, expected_generation: u32, token: &Secret, now: i64) -> Result<Account, Error> {
        self.usable()?;
        let dir = self.dir.as_deref().ok_or(Error::Isolated)?;
        let path = paths::file(dir);

        let list = accounts::read(&path)?;
        match list.locate(id) {
            accounts::Located::Active(account) if account.generation == expected_generation => {}
            // A sign-out that is under way, or was cut short. The account stays signed in when the
            // keychain refuses it, so the check under the lock decides.
            accounts::Located::Tombstoned(_) if list.is_leaving(id) => {}
            accounts::Located::Active(account) => {
                return Err(Error::StaleGeneration { id: id.to_owned(), expected: expected_generation, current: account.generation });
            }
            accounts::Located::Tombstoned(current) => {
                return Err(Error::StaleGeneration { id: id.to_owned(), expected: expected_generation, current });
            }
            accounts::Located::Unknown => return Err(Error::Unknown(id.to_owned())),
        }

        // Test only, and a no-op unless a test armed this store's own hook (see `race_hook`):
        // holds here, right after the first check above has read the pre-race generation and
        // right before the lock for the second one, so a test can run a competing sign-in or a
        // discard and re-add to completion in between. Without this, a test that only lines
        // threads up at their start cannot tell a build that correctly rejects at the second,
        // locked check apart from a pre-fix build that got lucky and rejected at the first,
        // unlocked one instead.
        #[cfg(test)]
        self.race_hook.pause();

        lock::with_lock(&path, || {
            let mut list = accounts::read(&path)?;
            match list.locate(id) {
                accounts::Located::Active(account) if account.generation == expected_generation => {
                    accounts::validate_target(account).map_err(Error::InvalidAccount)?;
                    let mut updated = account.clone();
                    updated.generation = updated.generation.checked_add(1).ok_or_else(|| Error::GenerationExhausted(id.to_owned()))?;
                    // A refresh of an account that is not in use is not a use of it. Its time would
                    // otherwise decide which account a later sign-out moves to.
                    if list.current_for_service(&account.service).is_some_and(|in_use| in_use.id == id) {
                        updated.last_used = now;
                    }
                    // Not `list.put`: a refresh is maintenance, never a reason to make this the
                    // account a person selected. See [`accounts::Accounts::refresh_in_place`].
                    list.refresh_in_place(id, updated);
                    // A list too large to write is refused here, with the earlier token in place.
                    let json = accounts::encode(&path, &list)?;
                    // The write and the commit are one atomic step from here on, with respect to
                    // every other mutator. sign_in and discard both take this same lock for
                    // their own keychain and list changes. Nothing can land between this put and
                    // this write.
                    // The refresh changed no row's handle, so the list names the same accounts as before.
                    self.put_token(dir, &list, id, token)?;
                    accounts::write_encoded(&path, &json)?;
                    list.get(id).cloned().ok_or_else(|| Error::Unknown(id.to_owned()))
                }
                accounts::Located::Active(account) => {
                    Err(Error::StaleGeneration { id: id.to_owned(), expected: expected_generation, current: account.generation })
                }
                accounts::Located::Tombstoned(current) => Err(Error::StaleGeneration { id: id.to_owned(), expected: expected_generation, current }),
                accounts::Located::Unknown => Err(Error::Unknown(id.to_owned())),
            }
        })
    }

    /// Makes an account the current one: the one its service uses, and the one [`Store::shared`]
    /// answers with, whichever service that was before.
    pub fn set_active(&self, id: &str) -> Result<(), Error> {
        let path = self.path().ok_or(Error::Isolated)?;
        lock::with_lock(&path, || {
            let mut list = accounts::read(&path)?;
            if !list.select_for_service(id) {
                return Err(Error::Unknown(id.to_owned()));
            }
            list.active = Some(id.to_owned());
            accounts::write(&path, &list)
        })
    }

    /// Makes an account the one its service uses, and leaves every other service on its account.
    ///
    /// [`Store::shared`] answers with it only when it already answered with one at the same
    /// service.
    pub fn set_active_for_service(&self, id: &str) -> Result<(), Error> {
        let path = self.path().ok_or(Error::Isolated)?;
        lock::with_lock(&path, || {
            let mut list = accounts::read(&path)?;
            if !list.select_for_service(id) {
                return Err(Error::Unknown(id.to_owned()));
            }
            accounts::write(&path, &list)
        })
    }

    /// Records that an application used the account, for a list that can show the most recent one.
    /// It never changes which account is active, overall or at its service.
    pub fn touch(&self, id: &str, now: i64) -> Result<(), Error> {
        let path = self.path().ok_or(Error::Isolated)?;
        lock::with_lock(&path, || {
            let mut list = accounts::read(&path)?;
            let mut account = list.get(id).cloned().ok_or_else(|| Error::Unknown(id.to_owned()))?;
            account.last_used = now;
            list.refresh_in_place(id, account);
            accounts::write(&path, &list)
        })
    }

    /// Clears an account here: the keychain entry and the row's tombstone, under one lock hold.
    ///
    /// Only the account's own service changes: its most recently used remaining account takes over,
    /// if there is one. Every other service keeps its account. See
    /// [`accounts::Accounts::remove_with_tombstone`].
    ///
    /// This is the local half of a sign-out only. Ending the session at the deployment, so every
    /// machine the person left one on drops it too, is a distinct call on the provider adapter; a
    /// consumer that wants both makes that call first, while the token can still be read, and then
    /// calls this. See the module documentation and RFC-0025's "Cross-app lifecycle guarantees".
    ///
    /// The keychain removal happens inside the same lock hold as the list write, not before it: a
    /// refresh racing this discard (see [`Store::update_token`]'s second check) must never be able
    /// to land its own keychain write back in between this call's keychain removal and its list
    /// write and so put the entry right back.
    ///
    /// A list that cannot be read or would be too large to write, and an account at the highest
    /// generation, refuse the call before the keychain is touched. The entry is never removed
    /// without the tombstone being ready to write. [`Store::forget`] still clears the entry then.
    ///
    /// The list is written twice: the tombstone before the keychain is touched, and the row goes after.
    /// When the keychain refuses, the list is put back and the account stays signed in. When the
    /// second write fails, the row stays with no token behind it. A refresh is then
    /// [`Error::StaleGeneration`], and calling this again removes the row. In a list so close to the size
    /// limit that the tombstone does not fit beside the whole row, the row is without its name, address,
    /// times and link until the second write, or until the list is put back.
    pub fn discard(&self, id: &str) -> Result<(), Error> {
        let dir = self.dir.as_deref().ok_or(Error::Isolated)?;
        let path = paths::file(dir);
        lock::with_lock(&path, || {
            let mut list = accounts::read(&path)?;
            if let Some(generation) = list.settled(id).map(|account| account.generation) {
                let before = accounts::read_capped(&path, "an account list")?.unwrap_or_default();
                let mut leaving = list.clone();
                leaving.bury(id, generation)?;
                // A list that another program wrote can have no room for the tombstone at all. The list is
                // then written once, after the token is gone, so the account can still be signed out.
                let leaving = accounts::encode_leaving(&path, &leaving, id);
                list.remove_with_tombstone(id, generation)?;
                let json = accounts::encode(&path, &list)?;
                let own = OwnEntries::read(dir)?;
                // For a refusal that leaves the account its token.
                let stays = |why: Error| {
                    if leaving.is_some() {
                        put_list_back(&path, &before);
                    }
                    why
                };
                // The tombstone is written before the keychain is touched. If the call ends before the
                // row is gone, a refresh of the session that was signed out is then stale, and cannot
                // store its token again.
                if let Some(leaving) = &leaving {
                    accounts::write_encoded(&path, leaving).map_err(stays)?;
                }
                match own {
                    Some(mut own) => {
                        let user = own.user(id);
                        if own.is_from_earlier_build(id) {
                            // First the note, or a sign-out cut short here would leave the earlier
                            // token to be copied again. A keychain that refuses it leaves the account
                            // signed in, here and on every other computer.
                            self.tokens.put(&user, &own_entries::cleared()).map_err(|why| stays(Error::Keychain(why)))?;
                            own.signed_out(dir, id)?;
                            // The token is gone, so a refusal here leaves the tombstone.
                            self.tokens.remove(&user).map_err(Error::Keychain)?;
                        } else {
                            self.tokens.remove(&user).map_err(|why| stays(Error::Keychain(why)))?;
                        }
                    }
                    // The folder has no entry of its own yet, and the others' stays.
                    None if self.starts_own_entries => {}
                    None => self.tokens.remove(id).map_err(|why| stays(Error::Keychain(why)))?,
                }
                accounts::write_encoded(&path, &json)?;
            }
            Ok(())
        })
    }

    /// Clears the keychain entry for an account and leaves its row on the list, at the next generation. A
    /// refresh that was already under way is then [`Error::StaleGeneration`] and does not store its
    /// token.
    ///
    /// Checked against isolation first. `Store::at(None, _)` keeps nothing; without this check an
    /// isolated store could still reach into the keychain and delete another application's
    /// shared credential on this same machine.
    ///
    /// A folder with its own entries clears only its own. For an account that an earlier build signed
    /// in, that entry then says the account has no token here. A later read would otherwise copy the
    /// token of the entry that build used, which stays. The computers that use one folder share its list,
    /// so a refresh under way on another one is stale too, as after a sign-in. The token there stays.
    ///
    /// When another application holds the accounts lock for too long, that is [`Error::Io`] and the entry
    /// is as it was. When the keychain refuses, the list is put back and a refresh under way goes
    /// through. The entry is also cleared when the list cannot be read or the lock file cannot be opened,
    /// and no refresh goes through then. When the list can be read and not written, or has no room for the
    /// change, the entry is cleared and the answer is [`Error::Io`], because a refresh under way can still
    /// store its token. Calling this again once the list can be written ends that.
    ///
    /// The list is written twice, as in [`Store::discard`]. When only the second write fails, the answer
    /// is `Ok` and the row stays marked as leaving. When the keychain refuses and the list cannot be put
    /// back, the token stays and the row is marked too. Every refresh of a marked row is
    /// [`Error::StaleGeneration`], also after the list is read again, until this, [`Store::discard`] or a
    /// sign-in ends it.
    ///
    /// In a list so close to the size limit that a longer generation does not fit, the row is without its
    /// name, address, link and the time it was added until the next sign-in. When the time of its last use
    /// does not fit either, the accounts of its service that were used before it can lose theirs too, and
    /// their rows follow it in the order of their last use.
    pub fn forget(&self, id: &str) -> Result<(), Error> {
        let dir = self.dir.as_deref().ok_or(Error::Isolated)?;
        let path = paths::file(dir);
        let starts_now = OwnEntries::read(dir)?.is_none() && self.starts_own_entries;
        // Nothing has used this folder since the update. Only an account that is on the list already
        // has a token to give up, and that takes an id.
        if starts_now && accounts::read(&path)?.get(id).is_none() {
            return Ok(());
        }
        let clear = || {
            let Some(mut own) = self.own_entries(dir, || accounts::read(&path))? else { return self.tokens.remove(id).map_err(Error::Keychain) };
            own.save_new(dir)?;
            let user = own.user(id);
            let cleared = if own.is_from_earlier_build(id) { self.tokens.put(&user, &own_entries::cleared()) } else { self.tokens.remove(&user) };
            cleared.map_err(Error::Keychain)
        };
        // Another application may be storing a refreshed token, or copying the one of an earlier build,
        // and would write it after the entry is cleared. The entry is still cleared where there can be no
        // lock. A new id needs the lock, or two applications could each write one.
        let unlockable = |why| if starts_now { Err(why) } else { clear() };
        lock::with_lock_or(&path, || clear_and_move_on(&path, id, clear), unlockable)
    }
}

/// Runs `clear`, which clears the account's entry, and moves its row to the next generation. Called with
/// the accounts lock held.
///
/// The list is written before and after, as in [`Store::discard`]. In between the row has a tombstone, so
/// a refresh is stale when the call is cut short, and a reader gets the generation the list goes back to
/// when the keychain refuses. When neither could be written, a refresh under way can still store its
/// token, and the error of the write is the answer.
fn clear_and_move_on(path: &Path, id: &str, clear: impl FnOnce() -> Result<(), Error>) -> Result<(), Error> {
    let lists = || {
        let before = accounts::read_capped(path, "an account list")?.unwrap_or_default();
        let mut list = accounts::read(path)?;
        // Every refresh of an account with no row is refused already. For a row that a call that was cut
        // short left with its tombstone, this call ends that one.
        let Some(row) = list.get(id) else { return Ok(None) };
        let generation = list.tombstone_generation(id).max(Some(row.generation)).unwrap_or(row.generation);
        list.bury(id, generation)?;
        let leaving = accounts::encode_leaving(path, &list, id);
        let mut settled = list.clone();
        if let Some(row) = list.get(id).cloned() {
            settled.put_back(row);
        }
        // `put_back` also records the account in use at each service. A list with room for the tombstone
        // can have none for those, and is then written as it was read, before anything of the row is left
        // out. The last form always fits when the tombstone did. It goes without the row's `last_used`
        // too, or a refresh could store its token.
        list.tombstones.retain(|tombstone| tombstone.id != id);
        let after = accounts::encode_whole(path, &settled)
            .or_else(|| accounts::encode_whole(path, &list))
            .or_else(|| accounts::encode_forgotten(path, &settled, id))
            .or_else(|| accounts::encode_forgotten(path, &list, id))
            .or_else(|| accounts::encode_leaving(path, &list, id));
        Ok::<_, Error>(Some((before, leaving, after)))
    };
    // A list that cannot be read, or an account at the highest generation, refuses every refresh.
    let Ok(Some((before, leaving, after))) = lists() else { return clear() };
    let guarded = leaving.as_ref().is_some_and(|json| accounts::write_encoded(path, json).is_ok());
    if let Err(why) = clear() {
        // Also after a write that failed, because the new list can be in place then.
        if leaving.is_some() {
            put_list_back(path, &before);
        }
        return Err(why);
    }
    // A list too large to write refuses a refresh as well, until another change makes room in it.
    let too_large = || Err(Error::Io("the account list is too large to write".to_owned()));
    match after.map_or_else(too_large, |json| accounts::write_encoded(path, &json)) {
        Err(e) if guarded => {
            log::warn!("an account whose token was cleared stays marked as leaving until the next sign-in: {e}");
            Ok(())
        }
        written => written,
    }
}

/// Writes the account list as it was before a call that the keychain refused. The account keeps its
/// token then, so its refreshes have to go on working.
fn put_list_back(path: &Path, before: &[u8]) {
    if let Err(e) = accounts::write_encoded(path, before) {
        log::warn!("an account that could not be signed out needs a new sign-in once its token expires: {e}");
    }
}

impl<S: TokenStore + std::fmt::Debug> std::fmt::Debug for Store<S> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Store").field("dir", &self.dir).field("tokens", &self.tokens).finish()
    }
}
