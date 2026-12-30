//! Craft ID: what an app needs to use it, the tokens of a session, and renewing and revoking them.
use crate::{
    clock::Clock,
    config::is_this_computer,
    error::{Error, ErrorKind},
    http::{Fail, Http},
    store::{self, SavedSignIn, SignInStore, exclusively},
};
use craft_publish::oauth::{form, random_text};
use craft_suite_account::Secret;
use serde_json::{Value, json};
use std::{
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::{Duration, SystemTime},
};

pub(crate) mod id_token;
pub(crate) mod sign_in;

const ISSUER: &str = "https://auth.craft.ing/realms/artcraft";
const DISCOVERY: &str = "/.well-known/openid-configuration";
/// What a saved Craft ID session starts with. A session of the website never does.
const SAVED: &str = "craft-id:";
/// The format of what follows [`SAVED`].
const FORMAT: u64 = 1;
/// Longer than any token the service gives.
const MAX_TOKEN: usize = 4096;
/// An access token this close to its end is renewed first.
const MARGIN: Duration = Duration::from_secs(30);
/// How long an access token lasts when the answer does not say.
const USUAL_LIFE: u64 = 300;
const LONGEST_LIFE: u64 = 24 * 60 * 60;

/// How a person signs in to ArtCraft.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum SignInWay {
    /// The approval page of the ArtCraft website, with a code to compare.
    #[default]
    Website,
    /// Craft ID in the browser, which sends the person back to the app.
    CraftId,
}

/// The registration of an app at Craft ID, for [`crate::AccountConfig::craft_id`].
///
/// This crate has none built in. The app has to be registered as a public native client with PKCE,
/// and the ArtCraft service as a resource that accepts its tokens.
#[derive(Clone)]
#[non_exhaustive]
pub struct CraftIdClient {
    /// The Craft ID service, or for tests an address on this computer such as
    /// `http://127.0.0.1:8080/realm`.
    pub issuer: String,
    /// The identifier the app is registered with.
    pub client_id: String,
    /// The registered path of the redirect address on `127.0.0.1`, such as `/callback`.
    pub callback_path: String,
    /// The identifier the ArtCraft service is registered with. The tokens work there only.
    pub resource: String,
    /// The scopes of [`Self::resource`] to ask for.
    pub scopes: Vec<String>,
    /// The name of the app on the page the browser ends on.
    pub app_name: String,
    /// Where renewed tokens are saved. It has to be the store that the sign-in is confirmed in.
    pub store: Arc<dyn SignInStore + Send + Sync>,
}

impl CraftIdClient {
    /// A registration at the Craft ID service, asking for no scopes of `resource`.
    pub fn new(
        app_name: impl Into<String>,
        client_id: impl Into<String>,
        callback_path: impl Into<String>,
        resource: impl Into<String>,
        store: Arc<dyn SignInStore + Send + Sync>,
    ) -> Self {
        Self {
            issuer: ISSUER.to_owned(),
            client_id: client_id.into(),
            callback_path: callback_path.into(),
            resource: resource.into(),
            scopes: Vec::new(),
            app_name: app_name.into(),
            store,
        }
    }

    /// Refuses an issuer other than Craft ID. One on this computer goes with an ArtCraft service on
    /// this computer, so a test server never gets a real token.
    pub(crate) fn check(&self, local: bool) -> Result<(), Error> {
        let here = self.issuer.strip_prefix("http://").and_then(|rest| rest.split('/').next()).is_some_and(is_this_computer);
        let fits = if local { here } else { self.issuer == ISSUER };
        if !fits {
            return Err(Error::new(ErrorKind::InvalidRequest, "the Craft ID address does not go with the ArtCraft account address"));
        }
        if !is_token(&self.client_id) || !is_token(&self.resource) || !self.scopes.iter().all(|scope| is_token(scope)) {
            return Err(Error::new(ErrorKind::InvalidRequest, "the Craft ID client ID, resource, or scopes are invalid"));
        }
        Ok(())
    }
}

/// What is known about the last use of a refresh token.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RefreshState {
    /// It can be used.
    Ready,
    /// A renewal is using it, or used it and the new tokens were not saved. No app sends it again.
    Sent,
    /// The answer to a renewal was lost. The next renewal tries it again.
    Unsure,
}

impl RefreshState {
    fn as_str(self) -> &'static str {
        match self {
            Self::Ready => "ready",
            Self::Sent => "sent",
            Self::Unsure => "unsure",
        }
    }

    fn read(body: &Value) -> Option<Self> {
        let state = body.get("refresh_state")?.as_str()?;
        [Self::Ready, Self::Sent, Self::Unsure].into_iter().find(|known| known.as_str() == state)
    }
}

/// The tokens of a session. Each renewal gives new ones and ends the refresh token before.
#[derive(Clone, Debug)]
struct Tokens {
    access: Secret,
    refresh: Secret,
    refresh_state: RefreshState,
    /// Names the last renewal that marked the refresh token as sent. Empty when there was none.
    mark: String,
    /// How many renewals came before.
    turn: u64,
    /// When the access token was asked for and when it ends, in Unix seconds of this computer.
    from: u64,
    ends: u64,
}

impl Tokens {
    /// Reads the answer of the token endpoint, asked at `from`. `old` is the refresh token that stays
    /// when the answer has none.
    fn read(body: &Value, old: Option<&Secret>, turn: u64, from: u64) -> Option<Self> {
        let token = |field: &str| reply_token(body, field).map(Secret::new);
        let refresh = if body.get("refresh_token").is_some() { token("refresh_token") } else { old.cloned() };
        body.get("token_type").and_then(Value::as_str).filter(|kind| kind.eq_ignore_ascii_case("bearer"))?;
        let life = match body.get("expires_in") {
            Some(life) => life.as_u64().filter(|life| *life > 0)?,
            None => USUAL_LIFE,
        }
        .min(LONGEST_LIFE);
        Some(Self {
            access: token("access_token")?,
            refresh: refresh?,
            refresh_state: RefreshState::Ready,
            mark: String::new(),
            turn,
            from,
            ends: from.saturating_add(life),
        })
    }

    /// The access token has not ended. One from the future means that the clock was set back, and then
    /// its end says nothing.
    fn lasts(&self, now: u64) -> bool {
        self.from <= now && now < self.ends
    }

    /// The access token lasts for one more request.
    fn is_fresh(&self, now: u64) -> bool {
        self.lasts(now) && self.lasts(now.saturating_add(MARGIN.as_secs()))
    }

    /// The renewal that made `mark` is the one that marked the refresh token as sent. No renewal has an
    /// empty mark.
    fn is_marked_by(&self, mark: &str) -> bool {
        self.refresh_state == RefreshState::Sent && !mark.is_empty() && self.mark == mark
    }
}

/// One Craft ID session. It keeps its `id` while its tokens change.
#[derive(Debug)]
pub(crate) struct Grant {
    id: String,
    /// The registration the tokens were given to. Craft ID renews them for no other, and the app that
    /// uses the saved session can have its own.
    client_id: String,
    resource: String,
    tokens: Mutex<Tokens>,
}

impl Grant {
    fn new(tokens: Tokens, client: &CraftIdClient) -> Result<Self, Error> {
        let id = random_text().map_err(|_| Error::new(ErrorKind::Internal, "this computer gave no random number"))?;
        Ok(Self { id, client_id: client.client_id.clone(), resource: client.resource.clone(), tokens: Mutex::new(tokens) })
    }

    pub fn is(&self, other: &Self) -> bool {
        self.id == other.id
    }

    fn tokens(&self) -> MutexGuard<'_, Tokens> {
        self.tokens.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The tokens, for taking them out of a message.
    pub fn secrets(&self) -> [Secret; 2] {
        let tokens = self.tokens();
        [tokens.access.clone(), tokens.refresh.clone()]
    }

    /// The text a store keeps.
    pub fn to_saved(&self) -> Secret {
        self.saved_with(&self.tokens())
    }

    fn saved_with(&self, tokens: &Tokens) -> Secret {
        let text = json!({
            "format": FORMAT,
            "id": self.id,
            "client": self.client_id,
            "resource": self.resource,
            "access": tokens.access.expose(),
            "refresh": tokens.refresh.expose(),
            "refresh_state": tokens.refresh_state.as_str(),
            "mark": tokens.mark,
            "turn": tokens.turn,
            "from": tokens.from,
            "ends": tokens.ends,
        });
        Secret::new(format!("{SAVED}{text}"))
    }

    /// Reads [`Self::to_saved`].
    pub fn read(saved: &str) -> Option<Self> {
        let body: Value = serde_json::from_str(saved.strip_prefix(SAVED)?).ok()?;
        let text = |field: &str| body.get(field).and_then(Value::as_str).filter(|text| is_token(text));
        let number = |field: &str| body.get(field).and_then(Value::as_u64);
        if number("format") != Some(FORMAT) {
            return None;
        }
        let tokens = Tokens {
            access: Secret::new(text("access")?),
            refresh: Secret::new(text("refresh")?),
            refresh_state: RefreshState::read(&body)?,
            mark: text("mark").unwrap_or_default().to_owned(),
            turn: number("turn")?,
            from: number("from")?,
            ends: number("ends")?,
        };
        let own = |field: &str| text(field).map(str::to_owned);
        Some(Self { id: own("id")?, client_id: own("client")?, resource: own("resource")?, tokens: Mutex::new(tokens) })
    }
}

/// Whether a saved session is one of Craft ID.
pub(crate) fn is_saved_form(saved: &str) -> bool {
    saved.starts_with(SAVED)
}

fn is_token(text: &str) -> bool {
    !text.is_empty() && text.len() <= MAX_TOKEN && text.bytes().all(|b| b.is_ascii_graphic())
}

fn reply_token<'a>(body: &'a Value, field: &str) -> Option<&'a str> {
    body.get(field).and_then(Value::as_str).filter(|text| is_token(text))
}

/// Where the service answers, from its own discovery document.
#[derive(Clone)]
struct Endpoints {
    authorization: String,
    token: String,
    revocation: String,
    keys: String,
}

impl Endpoints {
    /// Accepts the document of `issuer` with addresses on the same host.
    fn read(body: &Value, issuer: &str) -> Option<Self> {
        let (scheme, rest) = issuer.split_once("://")?;
        let origin = format!("{scheme}://{}/", rest.split('/').next()?);
        let address = |field: &str| {
            let address = body.get(field)?.as_str()?;
            let plain = address.bytes().all(|b| b.is_ascii_graphic() && !matches!(b, b'?' | b'#'));
            (plain && address.starts_with(&origin)).then(|| address.to_owned())
        };
        (body.get("issuer")?.as_str()? == issuer).then_some(())?;
        Some(Self {
            authorization: address("authorization_endpoint")?,
            token: address("token_endpoint")?,
            revocation: address("revocation_endpoint")?,
            keys: address("jwks_uri")?,
        })
    }

    fn revoke(&self, http: &Http, token: &str, client_id: &str) -> Result<(), Fail> {
        let body = form(&[("token", token), ("token_type_hint", "refresh_token"), ("client_id", client_id)]);
        let reply = http.craft_id_request(&self.revocation, Some(&body))?;
        if reply.status == 200 { Ok(()) } else { Err(Fail::refused_here(Error::new(ErrorKind::Provider, "Craft ID did not end the sign-in"))) }
    }
}

/// The Craft ID service for one app.
pub(crate) struct CraftId {
    client: CraftIdClient,
    clock: Arc<dyn Clock>,
    endpoints: Mutex<Option<Endpoints>>,
    /// The grant ID and tokens the store could not save: those of a renewal, or the ones from before a
    /// renewal that gave none, while the store still says that their refresh token was sent.
    unsaved: Mutex<Option<(String, Tokens)>>,
}

impl CraftId {
    pub fn new(client: CraftIdClient, clock: Arc<dyn Clock>) -> Self {
        Self { client, clock, endpoints: Mutex::default(), unsaved: Mutex::default() }
    }

    fn now(&self) -> u64 {
        self.clock.date().duration_since(SystemTime::UNIX_EPOCH).unwrap_or_default().as_secs()
    }

    /// Asks once and keeps the answer.
    fn endpoints(&self, http: &Http) -> Result<Endpoints, Fail> {
        let mut known = self.endpoints.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(known) = &*known {
            return Ok(known.clone());
        }
        let issuer = &self.client.issuer;
        let reply = http.craft_id_request(&format!("{issuer}{DISCOVERY}"), None)?;
        let found = (reply.status == 200).then_some(reply.body?).and_then(|body| Endpoints::read(&body, issuer));
        let found = found.ok_or_else(Fail::unexpected)?;
        *known = Some(found.clone());
        Ok(found)
    }

    /// Asks where the service answers, so that a call which holds the store's lock does not have to.
    pub fn prepare(&self, http: &Http) -> Result<(), Fail> {
        self.endpoints(http).map(drop)
    }

    /// An access token that works now. One that ends soon is renewed and saved first.
    pub fn access(&self, http: &Http, grant: &Grant) -> Result<Secret, Fail> {
        let mut tokens = grant.tokens();
        if !tokens.is_fresh(self.now()) {
            let endpoints = self.endpoints(http)?;
            let store = &*self.client.store;
            exclusively(store, || self.renew(http, &endpoints, grant, &mut tokens)).map_err(Fail::refused_here)??;
        }
        Ok(tokens.access.clone())
    }

    /// Renews the tokens inside [`SignInStore::exclusive`]. A refresh token works once, so another
    /// app must not use the same one meanwhile.
    fn renew(&self, http: &Http, endpoints: &Endpoints, grant: &Grant, own: &mut Tokens) -> Result<(), Fail> {
        let store = &*self.client.store;
        let saved = store::read(store).map_err(Fail::refused_here)?;
        let now = self.now();
        let same = |saved: &SavedSignIn| Grant::read(saved.session.expose()).filter(|found| found.is(grant));
        let Some((account, found)) = saved.and_then(|saved| same(&saved).map(|found| (saved.account, found))) else {
            // The person has not confirmed it yet, or another app signed out or signed someone else
            // in and ended it. Craft ID knows which, as long as the access token lasts.
            return if own.lasts(now) { Ok(()) } else { Err(Fail::refused_here(ended())) };
        };
        let found = found.tokens().clone();
        if found.turn >= own.turn {
            *own = found;
        }
        let mut unsaved = self.unsaved.lock().unwrap_or_else(PoisonError::into_inner);
        // A mark that this app could not take back can stay in the store when a second one is not saved.
        let mut mark = String::new();
        if let Some((id, tokens)) = &*unsaved
            && *id == grant.id
            // The mark of another renewal stays: its app may have used the token.
            && (tokens.turn > own.turn || (tokens.turn == own.turn && own.is_marked_by(&tokens.mark)))
        {
            *own = tokens.clone();
            mark.clone_from(&tokens.mark);
        }
        if own.is_fresh(now) {
            return Ok(());
        }
        if own.refresh_state == RefreshState::Sent {
            let message = "another app has to save the renewed ArtCraft sign-in, or you have to sign in again";
            return if own.lasts(now) { Ok(()) } else { Err(Fail::refused_here(Error::new(ErrorKind::Storage, message))) };
        }
        let not_saved = |kind| Error::new(kind, "the renewed ArtCraft sign-in could not be saved");
        let mut save = |tokens: &Tokens| {
            let saved = SavedSignIn::new(account.clone(), grant.saved_with(tokens));
            store.set(&saved)?;
            if store::read(store)?.as_ref() != Some(&saved) {
                return Err(not_saved(ErrorKind::Storage));
            }
            let _ = unsaved.take_if(|(id, _)| *id == grant.id);
            Ok::<(), Error>(())
        };
        // Mark the token before sending it so another app cannot reuse it if the new tokens are lost.
        let before = own.refresh_state;
        if mark.is_empty() {
            mark = random_text().map_err(|_| Fail::refused_here(Error::new(ErrorKind::Internal, "this computer gave no random number")))?;
        }
        let marked = Tokens { refresh_state: RefreshState::Sent, mark, ..own.clone() };
        if let Err(error) = save(&marked) {
            // The mark may be in the store all the same. The next renewal by this app takes it back.
            if save(own).is_err() {
                *unsaved = Some((grant.id.clone(), Tokens { refresh_state: before, ..marked }));
            }
            return Err(Fail::refused_here(not_saved(error.kind)));
        }
        *own = marked;
        let body = form(&[
            ("grant_type", "refresh_token"),
            ("refresh_token", own.refresh.expose()),
            ("client_id", &grant.client_id),
            ("resource", &grant.resource),
        ]);
        // After a lost answer the next call sends the same token again. When Craft ID did renew it,
        // the new tokens are out of reach, and the second request ends the session there.
        let renewed = self.ask_for_tokens(http, endpoints, &body, own, now);
        let renewed = match renewed {
            Ok(tokens) => tokens,
            Err(fail) => {
                let refresh_state = if fail.lost {
                    RefreshState::Unsure
                } else if fail.error.kind == ErrorKind::Auth {
                    RefreshState::Ready
                } else {
                    before
                };
                let restored = Tokens { refresh_state, ..own.clone() };
                // The next renewal by this app goes on from here when the store keeps the mark.
                if save(&restored).is_err() {
                    *unsaved = Some((grant.id.clone(), restored.clone()));
                }
                *own = restored;
                return Err(fail);
            }
        };
        // A store that refuses now is asked once more. The next renewal by this app saves again.
        if save(&renewed).or_else(|_| save(&renewed)).is_err() {
            *unsaved = Some((grant.id.clone(), renewed.clone()));
        }
        *own = renewed;
        Ok(())
    }

    /// Renews the tokens. An unreadable success can still spend the refresh token.
    fn ask_for_tokens(&self, http: &Http, endpoints: &Endpoints, body: &str, old: &Tokens, now: u64) -> Result<Tokens, Fail> {
        let reply = http.craft_id_request(&endpoints.token, Some(body))?;
        if reply.status == 200 {
            return reply
                .body
                .and_then(|answer| Tokens::read(&answer, Some(&old.refresh), old.turn.saturating_add(1), now).ok_or_else(Fail::unexpected))
                .map_err(|fail| Fail { lost: true, ..fail });
        }
        let over = reply.body.is_ok_and(|body| body.get("error").and_then(Value::as_str) == Some("invalid_grant"));
        Err(Fail::refused_here(if over { ended() } else { Error::new(ErrorKind::Provider, "Craft ID did not accept the request") }))
    }

    /// Ends the session at Craft ID. Craft ID also answers 200 for a token it no longer knows, so
    /// that answer counts only when the refresh token was ready to use.
    pub fn end(&self, http: &Http, grant: &Grant) -> Result<(), Fail> {
        let endpoints = self.endpoints(http)?;
        let tokens = grant.tokens().clone();
        let mut unsaved = self.unsaved.lock().unwrap_or_else(PoisonError::into_inner);
        let tokens = match &*unsaved {
            Some((id, newer)) if *id == grant.id && newer.turn > tokens.turn => newer,
            _ => &tokens,
        };
        endpoints.revoke(http, tokens.refresh.expose(), &grant.client_id)?;
        if tokens.refresh_state != RefreshState::Ready {
            let message = "the newest tokens of this sign-in were not saved, so it can still be open at Craft ID";
            return Err(Fail::refused_here(Error::new(ErrorKind::Storage, message)));
        }
        let _ = unsaved.take_if(|(id, _)| *id == grant.id);
        Ok(())
    }
}

fn ended() -> Error {
    Error::new(ErrorKind::Auth, "the ArtCraft sign-in has ended")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_discovery_document_must_be_the_issuers_own_and_stay_on_its_host() {
        let issuer = "https://id.example/realm";
        let document = |issuer: &str, token: &str| {
            json!({
                "issuer": issuer,
                "authorization_endpoint": "https://id.example/realm/auth",
                "token_endpoint": token,
                "revocation_endpoint": "https://id.example/realm/revoke",
                "jwks_uri": "https://id.example/realm/certs",
            })
        };
        assert!(Endpoints::read(&document(issuer, "https://id.example/realm/token"), issuer).is_some());
        assert!(Endpoints::read(&document("https://id.example/other", "https://id.example/realm/token"), issuer).is_none());
        for elsewhere in ["https://id.example.evil.test/token", "http://id.example/realm/token", "https://evil.test/id.example/"] {
            assert!(Endpoints::read(&document(issuer, elsewhere), issuer).is_none(), "{elsewhere}");
        }
    }

    #[test]
    fn an_access_token_is_renewed_before_its_end_and_when_the_clock_was_set_back() {
        let answer = json!({"access_token": "a", "refresh_token": "r", "token_type": "Bearer", "expires_in": 300});
        let tokens = Tokens::read(&answer, None, 0, 1_000).unwrap();
        assert!(tokens.is_fresh(1_000));
        assert!(!tokens.is_fresh(1_299), "it ends while the request is on its way");
        assert!(!tokens.is_fresh(900), "the clock was set back");
    }

    #[test]
    fn only_a_named_renewal_can_have_marked_a_token() {
        let answer = json!({"access_token": "a", "refresh_token": "r", "token_type": "Bearer"});
        let mut tokens = Tokens::read(&answer, None, 0, 1_000).unwrap();
        tokens.refresh_state = RefreshState::Sent;
        assert!(!tokens.is_marked_by(""), "the saved form had no mark");
        tokens.mark = "one".to_owned();
        assert!(tokens.is_marked_by("one") && !tokens.is_marked_by("two"));
        tokens.refresh_state = RefreshState::Ready;
        assert!(!tokens.is_marked_by("one"));
    }

    #[test]
    fn only_an_absent_lifetime_uses_the_usual_one() {
        let mut answer = json!({"access_token": "a", "refresh_token": "r", "token_type": "Bearer"});
        let from = 1_000;
        assert_eq!(Tokens::read(&answer, None, 0, from).unwrap().ends, from + USUAL_LIFE);
        for life in [json!(null), json!("300"), json!(true), json!(0), json!(-1), json!(1.5)] {
            answer["expires_in"] = life;
            assert!(Tokens::read(&answer, None, 0, from).is_none(), "{answer}");
        }
    }
}
