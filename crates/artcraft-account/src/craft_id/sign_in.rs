//! A sign-in with Craft ID in the browser: the link, the browser's return, and the tokens for its code.
use super::{CraftId, Endpoints, Grant, Tokens, id_token, reply_token};
use crate::{
    clock::CancelToken,
    error::{Error, ErrorKind},
    http::{Fail, Http, server_time},
    service::Core,
    session::{Session, Unsaved},
    sign_in::{EndReason, SignInEnded, end},
};
use craft_publish::{
    PublishError,
    oauth::{Loopback, Pkce, Received, form, parse_query, random_text},
};
use craft_suite_account::Secret;
use serde_json::Value;
use std::{sync::Arc, time::Duration};

/// `openid` gives the ID token, and `offline_access` a refresh token that works after the browser's
/// own sign-in has ended.
const SCOPES: &str = "openid offline_access";
/// Longer than any code or state.
const MAX_FIELD: usize = 4096;

/// The part of a [`crate::PendingSignIn`] that waits for the browser's return.
pub(crate) struct BrowserReturn {
    listener: Loopback,
    redirect: String,
    state: String,
    nonce: String,
    pkce: Pkce,
    endpoints: Endpoints,
}

/// What the browser came back with.
enum Came {
    Code(String),
    Declined,
    /// An error, or an answer that is not whole.
    Refused,
}

impl BrowserReturn {
    /// Asks where the service answers, listens for the browser, and gives the link to open.
    pub fn start(craft_id: &CraftId, http: &Http) -> Result<(Self, Secret), Error> {
        let endpoints = craft_id.endpoints(http).map_err(|fail| fail.error)?;
        let client = &craft_id.client;
        let listener = Loopback::bind_at(&client.app_name, &client.callback_path).map_err(not_ready)?;
        let redirect = listener.redirect_uri().map_err(not_ready)?;
        let (state, nonce) = (random_text().map_err(not_ready)?, random_text().map_err(not_ready)?);
        let pkce = Pkce::generate().map_err(not_ready)?;
        let scopes = client.scopes.iter().fold(SCOPES.to_owned(), |all, scope| format!("{all} {scope}"));
        let query = form(&[
            ("client_id", &client.client_id),
            ("redirect_uri", &redirect),
            ("response_type", "code"),
            ("scope", &scopes),
            ("state", &state),
            ("nonce", &nonce),
            ("code_challenge", &pkce.challenge()),
            ("code_challenge_method", "S256"),
            // Without it the service gives no `offline_access`.
            ("prompt", "consent"),
            ("resource", &client.resource),
        ]);
        let link = Secret::new(format!("{}?{query}", endpoints.authorization));
        Ok((Self { listener, redirect, state, nonce, pkce, endpoints }, link))
    }

    /// Waits for the browser, trades its code for tokens and checks whose they are for.
    pub fn wait(&self, core: &Arc<Core>, cancel: &CancelToken, ends: Duration) -> Result<Unsaved, SignInEnded> {
        let craft_id = core.http.craft_id().map_err(|fail| EndReason::Failed(fail.error))?;
        let code = self.code(craft_id, core, cancel, ends)?;
        let asked = craft_id.now();
        let body = form(&[
            ("grant_type", "authorization_code"),
            ("code", &code),
            ("redirect_uri", &self.redirect),
            ("code_verifier", self.pkce.verifier()),
            ("client_id", &craft_id.client.client_id),
            ("resource", &craft_id.client.resource),
        ]);
        let stopped = |reason| if cancel.is_cancelled() { EndReason::Cancelled } else { reason };
        // A code works once, so this is never sent again.
        let reply = core.http.craft_id_request(&self.endpoints.token, Some(&body));
        let reply = reply.map_err(|fail| unsure(stopped(EndReason::Failed(fail.error)), fail.lost))?;
        let answer = match (reply.status, reply.body) {
            (200, Ok(answer)) => answer,
            // The service gave tokens out, and nothing here can read them.
            (200, Err(fail)) => return Err(unsure(stopped(EndReason::Failed(fail.error)), true)),
            _ => return Err(stopped(EndReason::Failed(not_accepted())).into()),
        };
        let Some(tokens) = Tokens::read(&answer, None, 0, asked) else {
            let revoked = reply_token(&answer, "refresh_token")
                .is_some_and(|token| self.endpoints.revoke(&core.http, token, &craft_id.client.client_id).is_ok());
            return Err(unsure(stopped(EndReason::Failed(Fail::unexpected().error)), !revoked));
        };
        let grant = Grant::new(tokens, &craft_id.client).map_err(|error| unsure(stopped(EndReason::Failed(error)), true))?;
        let unsaved = Unsaved::new(Arc::clone(core), Session::craft_id(grant));
        if cancel.is_cancelled() {
            return Err(end(unsaved, EndReason::Cancelled));
        }
        let now = server_time(reply.date.as_deref()).map_or_else(|| asked.cast_signed(), |date| date.as_second());
        match self.check(craft_id, core, cancel, &answer, now) {
            _ if cancel.is_cancelled() => Err(end(unsaved, EndReason::Cancelled)),
            Ok(()) => Ok(unsaved),
            Err(error) => Err(end(unsaved, EndReason::Failed(error))),
        }
    }

    fn code(&self, craft_id: &CraftId, core: &Core, cancel: &CancelToken, ends: Duration) -> Result<String, SignInEnded> {
        let left = || ends.saturating_sub(core.clock.now());
        let app = &craft_id.client.app_name;
        let read = |target: &str| {
            let Some(value) = self.read(target, &craft_id.client.issuer) else {
                let page = format!("This answer does not belong to the sign-in {app} is waiting for. {app} is still waiting.");
                return Received::NotOurs { page };
            };
            let page = match value {
                Came::Code(_) => format!("Go back to {app} to finish signing in. You can close this tab."),
                Came::Declined | Came::Refused => format!("You are not signed in. You can close this tab and try again in {app}."),
            };
            Received::Answer { page, value }
        };
        let came = self.listener.receive(&read, &|| cancel.is_cancelled() || left().is_zero(), left());
        // A cancel stands also against an answer that came at the same moment. Its code is not used.
        let reason = match came {
            _ if cancel.is_cancelled() => EndReason::Cancelled,
            Ok(Came::Code(code)) => return Ok(code),
            Ok(Came::Declined) => EndReason::Declined,
            Ok(Came::Refused) => EndReason::Failed(not_accepted()),
            Err(PublishError::Io(_)) => EndReason::Failed(Error::new(ErrorKind::Internal, NOT_READY)),
            Err(_) => EndReason::Expired,
        };
        Err(reason.into())
    }

    /// `None` for a request that does not carry this sign-in's state.
    fn read(&self, target: &str, issuer: &str) -> Option<Came> {
        let (_, query) = target.split_once('?')?;
        let fields = parse_query(query)?;
        // A field that is there twice counts as missing.
        let field = |name: &str| {
            let mut found = fields.iter().filter(|(key, _)| key == name).map(|(_, value)| value.as_str());
            found.next().filter(|_| found.next().is_none())
        };
        if field("state") != Some(self.state.as_str()) {
            return None;
        }
        let has_error = fields.iter().any(|(key, _)| key == "error");
        Some(match (field("code"), field("iss")) {
            _ if field("error") == Some("access_denied") => Came::Declined,
            // RFC 9207: an answer of another issuer is not used.
            (Some(code), Some(from)) if !has_error && from == issuer && !code.is_empty() && code.len() <= MAX_FIELD => Came::Code(code.to_owned()),
            _ => Came::Refused,
        })
    }

    /// Whether the answer is for this sign-in and gives what was asked for. A cancel stops the attempts to
    /// read the service's keys.
    fn check(&self, craft_id: &CraftId, core: &Core, cancel: &CancelToken, answer: &Value, now: i64) -> Result<(), Error> {
        let client = &craft_id.client;
        let text = |field: &str| answer.get(field).and_then(Value::as_str);
        // An answer without scopes means that all were given.
        if let Some(scope) = answer.get("scope")
            && !scope.as_str().is_some_and(|all| client.scopes.iter().all(|scope| all.split(' ').any(|one| one == scope)))
        {
            return Err(Error::new(ErrorKind::Provider, "Craft ID did not give this app access to ArtCraft"));
        }
        let keys = core.retry(|| {
            if cancel.is_cancelled() {
                return Err(Error::new(ErrorKind::Cancelled, "the sign-in was stopped"));
            }
            let reply = core.http.craft_id_request(&self.endpoints.keys, None).map_err(|fail| fail.error)?;
            if reply.status == 200 { reply.body.map_err(|fail| fail.error) } else { Err(Fail::unexpected().error) }
        })?;
        let expected = id_token::Expected { issuer: &client.issuer, client_id: &client.client_id, nonce: &self.nonce, now };
        if text("id_token").is_some_and(|token| id_token::is_valid(token, &keys, &expected)) {
            return Ok(());
        }
        Err(Error::new(ErrorKind::Provider, "Craft ID sent a sign-in that is not for this app"))
    }
}

const NOT_READY: &str = "this computer could not get ready for the browser's return";

fn not_ready(error: PublishError) -> Error {
    match error {
        PublishError::Config(why) => Error::new(ErrorKind::InvalidRequest, why),
        _ => Error::new(ErrorKind::Internal, NOT_READY),
    }
}

fn not_accepted() -> Error {
    Error::new(ErrorKind::Provider, "Craft ID did not accept the sign-in")
}

fn unsure(reason: EndReason, maybe_open: bool) -> SignInEnded {
    SignInEnded { reason, still_open: None, maybe_open }
}
