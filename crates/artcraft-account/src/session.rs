//! The session: the secret itself, and the guard that ends one nobody saved.
use crate::{
    craft_id::{self, Grant, SignInWay},
    error::{Error, ErrorKind},
    service::Core,
    store::{self, SavedSignIn, SignInStore},
};
use craft_suite_account::Secret;
use std::{fmt, sync::Arc};

/// Longer than any session the server signs.
const MAX_LEN: usize = 4096;

/// A signed-in session. It works as the whole account, so `Debug` does not show it. The tokens of a
/// Craft ID session change while it is used, and its clones share them.
#[derive(Clone, Debug)]
pub struct Session(Kind);

#[derive(Clone, Debug)]
pub(crate) enum Kind {
    Website(Secret),
    CraftId(Arc<Grant>),
}

impl Session {
    /// The saved session, or `None` when nobody is signed in.
    ///
    /// # Errors
    /// [`ErrorKind::Damaged`] when the saved sign-in can never be used, so
    /// [`crate::ArtCraftAccount::forget_unreadable`] can remove it. Any other kind, such as a locked
    /// keychain, says nothing about the session, so keep it. The message does not repeat what the
    /// store said.
    pub fn load(store: &dyn SignInStore) -> Result<Option<Self>, Error> {
        let Some(saved) = store::read(store)? else {
            return Ok(None);
        };
        Self::read(saved.session.expose()).map(Some).ok_or_else(|| Error::new(ErrorKind::Damaged, "the saved ArtCraft sign-in is damaged"))
    }

    /// The way the person signed in.
    pub fn way(&self) -> SignInWay {
        match self.0 {
            Kind::Website(_) => SignInWay::Website,
            Kind::CraftId(_) => SignInWay::CraftId,
        }
    }

    /// Reads what a store keeps.
    pub(crate) fn read(saved: &str) -> Option<Self> {
        if craft_id::is_saved_form(saved) { Grant::read(saved).map(Self::craft_id) } else { Self::website(saved) }
    }

    /// A session of the website. Accepts only what can travel in a request header.
    pub(crate) fn website(value: &str) -> Option<Self> {
        let fits = !value.is_empty() && value.len() <= MAX_LEN && !craft_id::is_saved_form(value);
        (fits && value.bytes().all(|b| b.is_ascii_graphic())).then(|| Self(Kind::Website(Secret::new(value))))
    }

    pub(crate) fn craft_id(grant: Grant) -> Self {
        Self(Kind::CraftId(Arc::new(grant)))
    }

    pub(crate) fn kind(&self) -> &Kind {
        &self.0
    }

    /// The text a store keeps.
    pub(crate) fn to_saved(&self) -> Secret {
        match &self.0 {
            Kind::Website(session) => session.clone(),
            Kind::CraftId(grant) => grant.to_saved(),
        }
    }

    /// Whether both are one session, also when one of them has older tokens.
    pub(crate) fn is(&self, other: &Self) -> bool {
        match (&self.0, &other.0) {
            (Kind::Website(one), Kind::Website(other)) => one == other,
            (Kind::CraftId(one), Kind::CraftId(other)) => one.is(other),
            _ => false,
        }
    }

    /// The store's copy of this session, with its current tokens.
    pub(crate) fn saved_in(&self, store: &dyn SignInStore) -> Result<Option<SavedSignIn>, Error> {
        Ok(store::read(store)?.filter(|saved| Self::read(saved.session.expose()).is_some_and(|saved| self.is(&saved))))
    }
}

/// The same error without the session `saved`, which a store may repeat whole or one token of.
pub(crate) fn hidden(error: Error, saved: &Secret) -> Error {
    let error = error.hiding(&[saved]);
    match Session::read(saved.expose()) {
        Some(Session(Kind::CraftId(grant))) => {
            let [access, refresh] = grant.secrets();
            error.hiding(&[&access, &refresh])
        }
        None if craft_id::is_saved_form(saved.expose()) => Error { message: "the saved Craft ID sign-in is unreadable".into(), ..error },
        _ => error,
    }
}

/// A session that is open on the server and saved nowhere. Dropping it makes one attempt to end
/// it, so a closed dialog or a panic does not leave it open.
pub(crate) struct Unsaved {
    core: Arc<Core>,
    session: Option<Session>,
}

impl Unsaved {
    pub fn new(core: Arc<Core>, session: Session) -> Self {
        Self { core, session: Some(session) }
    }

    pub fn session(&self) -> Option<&Session> {
        self.session.as_ref()
    }

    pub fn core(&self) -> Arc<Core> {
        Arc::clone(&self.core)
    }

    /// The session has been saved, so it stays open.
    pub fn keep(mut self) {
        self.session = None;
    }

    pub fn end(mut self) -> Result<(), StillOpen> {
        match self.session.take() {
            Some(session) => end(Arc::clone(&self.core), session),
            None => Ok(()),
        }
    }
}

impl Drop for Unsaved {
    fn drop(&mut self) {
        if let Some(session) = self.session.take() {
            // Nobody is left to tell.
            let _ = self.core.end_once(&session);
        }
    }
}

/// Ends a session on the server, or gives it back.
pub(crate) fn end(core: Arc<Core>, session: Session) -> Result<(), StillOpen> {
    match core.end(&session) {
        Ok(()) => Ok(()),
        Err(error) => Err(StillOpen::new(core, session, error)),
    }
}

/// A session that is still open. ArtCraft accepts it until it expires, so tell the person.
#[must_use = "the session is still open on the server"]
pub struct StillOpen(Box<Open>);

struct Open {
    core: Arc<Core>,
    session: Session,
    error: Error,
}

impl StillOpen {
    pub(crate) fn new(core: Arc<Core>, session: Session, error: Error) -> Self {
        Self(Box::new(Open { core, session, error }))
    }

    /// Why it is still open.
    pub fn error(&self) -> &Error {
        &self.0.error
    }

    /// Tries to end it, up to three times. Blocks for up to two and a half minutes with the
    /// default time limits.
    ///
    /// # Errors
    /// Gives the session back when it still could not be ended.
    pub fn end(self) -> Result<(), Self> {
        end(self.0.core, self.0.session)
    }
}

impl fmt::Debug for StillOpen {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("StillOpen").field("error", &self.0.error).finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_unreadable_craft_id_sign_in_hides_its_tokens() {
        let saved = Secret::new(r#"craft-id:{"format":2,"access":"needle-access"}"#);
        let error = Error { retry_after_secs: Some(30), ..Error::new(ErrorKind::Storage, "could not store needle-access") };
        let hidden = hidden(error, &saved);
        assert!(!hidden.message.contains("needle-access"));
        assert_eq!((hidden.kind, hidden.retry_after_secs), (ErrorKind::Storage, Some(30)));
    }
}
