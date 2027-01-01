//! A signed-in account: who it is, what it has, and signing out.
use crate::{
    config::AccountConfig,
    craft_id::SignInWay,
    error::{Error, ErrorKind},
    http::Http,
    library::Library,
    service::Core,
    session::{Session, hidden},
    sign_in::PendingSignIn,
    store::{SignInStore, exclusively},
};
use serde_json::Value;
use std::{fmt, sync::Arc};

/// Longer than any name or identifier the server gives.
const MAX_TEXT: usize = 256;

/// Whose account it is.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Account {
    /// The server's identifier. It tells two accounts apart and is not a secret.
    pub id: String,
    /// The name to show, as in `@mira`.
    pub username: String,
}

impl Account {
    /// For a [`SignInStore`] that reads one back.
    pub fn new(id: impl Into<String>, username: impl Into<String>) -> Self {
        Self { id: id.into(), username: username.into() }
    }

    pub(crate) fn read(body: &Value) -> Option<Self> {
        // The server allows ASCII names only, so a hidden or look-alike character is refused.
        Some(Self { id: plain_text(body.pointer("/user/user_token")?)?, username: plain_text(body.pointer("/user/username")?)? })
    }
}

/// A name or an identifier of visible ASCII characters.
pub(crate) fn plain_text(value: &Value) -> Option<String> {
    let text = value.as_str()?;
    let plain = text.bytes().all(|b| b.is_ascii_graphic());
    (plain && !text.is_empty() && text.len() <= MAX_TEXT).then(|| text.to_owned())
}

/// A sign-out that did not finish.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct SignOutFailed {
    pub error: Error,
    /// The server ended the session, and only removing it from this computer failed. When false,
    /// the saved session was left as it was.
    pub ended: bool,
}

/// What the server says about a saved session.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum SessionCheck {
    SignedIn(Account),
    /// Expired, ended, or the account is not allowed in. The server gives one answer for all.
    SignedOut,
    /// The server cannot read the session at all.
    NotAccepted,
}

/// The credit balance. The server spends monthly credits before banked ones.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Credits {
    pub free: u64,
    /// From the plan, renewed each month.
    pub monthly: u64,
    /// Bought.
    pub banked: u64,
    pub total: u64,
}

impl Credits {
    pub(crate) fn read(body: &Value) -> Option<Self> {
        let amount = |field: &str| body.get(field)?.as_u64();
        Some(Self {
            free: amount("free_credits")?,
            monthly: amount("monthly_credits")?,
            banked: amount("banked_credits")?,
            total: amount("sum_total_credits")?,
        })
    }
}

/// The ArtCraft account service.
#[derive(Clone)]
pub struct ArtCraftAccount {
    core: Arc<Core>,
}

impl fmt::Debug for ArtCraftAccount {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ArtCraftAccount").finish_non_exhaustive()
    }
}

impl ArtCraftAccount {
    /// Sends nothing.
    ///
    /// # Errors
    /// Refuses an address that is neither the ArtCraft service nor on this computer, and a Craft ID
    /// address that is not the real one when the other is, or the reverse. The Craft ID client ID,
    /// resource, and each scope must have 1 to 4,096 visible ASCII characters without spaces.
    pub fn new(config: AccountConfig) -> Result<Self, Error> {
        let local = config.is_local()?;
        if let Some(client) = &config.craft_id {
            client.check(local)?;
        }
        Ok(Self { core: Arc::new(Core { http: Http::new(&config, local), clock: config.clock, local, sign_in: config.sign_in }) })
    }

    /// The way [`Self::start_sign_in`] goes, from [`AccountConfig::sign_in`]. [`Session::way`] says it
    /// for the saved one.
    pub fn sign_in_way(&self) -> SignInWay {
        self.core.sign_in
    }

    /// The pictures and folders of the person this session belongs to. Sends nothing.
    pub fn library(&self, session: &Session) -> Library {
        Library::new(Arc::clone(&self.core), session.clone())
    }

    /// Makes pictures for `session` and keeps them in `records`, which has to be of the same account.
    /// Sends nothing.
    #[cfg(feature = "generate")]
    pub fn generator(&self, session: &Session, records: &crate::generate::Records) -> crate::generate::Generator {
        crate::generate::Generator::new(Arc::clone(&self.core), session.clone(), records.clone())
    }

    /// Gives a link to open in the browser. [`AccountConfig::sign_in`] says where it leads. Sends one
    /// request at most and never repeats it, so a lost answer is an error and the person decides
    /// whether to start again.
    ///
    /// Call [`Session::load`] first. When the store cannot be read, the sign-in cannot be saved.
    ///
    /// # Errors
    /// No connection, too many attempts from this network, a server fault, or a link that does
    /// not lead to the ArtCraft approval page. [`ErrorKind::Internal`] for [`SignInWay::CraftId`]
    /// without [`AccountConfig::craft_id`], or when this computer cannot listen for the browser.
    pub fn start_sign_in(&self) -> Result<PendingSignIn, Error> {
        PendingSignIn::start(&self.core)
    }

    /// Asks whether a saved session still works.
    ///
    /// # Errors
    /// No usable answer. That says nothing about the session, so keep it.
    pub fn check_session(&self, session: &Session) -> Result<SessionCheck, Error> {
        self.core.check(session).map_err(|fail| fail.error)
    }

    /// Reads the balance.
    ///
    /// # Errors
    /// [`ErrorKind::Auth`] when the session has ended. The server answers a session it cannot read
    /// with a general error, so after two errors in a row call [`Self::check_session`]. An unknown
    /// balance is an error and never 0.
    pub fn credits(&self, session: &Session) -> Result<Credits, Error> {
        self.core.credits(session)
    }

    /// Ends the saved session on the server, then removes it from the store. Does nothing when none
    /// is saved. A session another app saved meanwhile stays.
    ///
    /// Each call signs out the account that is saved when it starts. Another app can have signed
    /// someone else in since a failed call, so show who is signed in before trying again.
    ///
    /// A store made of several shows only its first session. When it holds an older one behind this
    /// one, that one is removed without being ended.
    ///
    /// # Errors
    /// When the server did not confirm the end, the saved session stays so the person can try
    /// again. [`Self::forget`] removes it without the server. When the store cannot say whether it
    /// still holds this session, nothing is removed.
    pub fn sign_out(&self, store: &dyn SignInStore) -> Result<(), SignOutFailed> {
        let before = |error| SignOutFailed { error, ended: false };
        let Some(session) = Session::load(store).map_err(before)? else {
            return Ok(());
        };
        if session.way() == SignInWay::CraftId {
            return self.sign_out_craft_id(&session, store);
        }
        self.core.end_once(&session).map_err(before)?;
        exclusively(store, || remove(&session, store)).and_then(|removed| removed).map_err(|error| SignOutFailed { error, ended: true })
    }

    /// Ends a Craft ID session and removes it while no other app can renew it. A renewal meanwhile
    /// would leave the token that was read here without effect.
    fn sign_out_craft_id(&self, session: &Session, store: &dyn SignInStore) -> Result<(), SignOutFailed> {
        let before = |error| SignOutFailed { error, ended: false };
        let http = &self.core.http;
        http.craft_id().and_then(|craft_id| craft_id.prepare(http)).map_err(|fail| before(fail.error))?;
        let signed_out = exclusively(store, || {
            let Some(now) = Session::load(store).map_err(before)?.filter(|now| now.is(session)) else {
                return self.core.end_once(session).map_err(before);
            };
            self.core.end_once(&now).map_err(before)?;
            remove(&now, store).map_err(|error| SignOutFailed { error, ended: true })
        });
        signed_out.map_err(before)?
    }

    /// Removes a saved session from this computer only. ArtCraft accepts it until it expires, so say
    /// that before calling this. A different session another app saved meanwhile stays.
    ///
    /// # Errors
    /// The store could not be read, or could not remove it.
    pub fn forget(session: &Session, store: &dyn SignInStore) -> Result<(), Error> {
        exclusively(store, || remove(session, store))?
    }

    /// Removes a saved sign-in for which [`Session::load`] gave `why`. One that can be read by now
    /// stays.
    ///
    /// Call it for [`ErrorKind::Damaged`]. When another error does not go away, ask the person
    /// first: the session may work again later, and nothing ends it on the server. Nobody can tell
    /// whose sign-in an unreadable one is, so one that another app saved since `why` is removed too
    /// when reading it fails the same way.
    ///
    /// # Errors
    /// The store could not remove it, or gives an error of another kind than `why` by now. Then
    /// nothing is removed. The message does not repeat what the store said.
    pub fn forget_unreadable(why: &Error, store: &dyn SignInStore) -> Result<(), Error> {
        exclusively(store, || match Session::load(store) {
            Ok(_) => Ok(()),
            Err(now) if now.kind != why.kind => Err(now),
            Err(_) => store.delete().map_err(|error| Error::new(error.kind, NOT_REMOVED)),
        })?
    }
}

const NOT_REMOVED: &str = "the ArtCraft sign-in could not be removed from this computer";

/// Removes this session from the store, unless the store holds another one by now.
fn remove(session: &Session, store: &dyn SignInStore) -> Result<(), Error> {
    let Some(saved) = session.saved_in(store)? else {
        return Ok(());
    };
    store.delete().map_err(|error| hidden(hidden(error, &saved.session), &session.to_saved()))?;
    // A store made of several can leave a place it is not allowed to write to.
    if session.saved_in(store)?.is_some() { Err(Error::new(ErrorKind::Storage, NOT_REMOVED)) } else { Ok(()) }
}
