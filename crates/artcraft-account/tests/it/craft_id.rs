//! Signing in with Craft ID, against a stand-in for that service and for ArtCraft on one address.
use crate::fake::{APPROVAL, CHECK, CREDITS, LOGOUT, SESSION, START, TestClock, approved, created, cut_off, json, link, signed_in, status};
use crate::server::{Recorded, Reply, Server};
use crate::stores::{Lock, TestStore};
use aws_lc_rs::{
    rand::SystemRandom,
    rsa::{KeyPair as RsaKeyPair, KeySize},
    signature::{KeyPair as _, RSA_PKCS1_SHA256},
};
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use craft_artcraft_account::{
    AccountConfig, ArtCraftAccount, CancelToken, Clock, CraftIdClient, EndReason, Error, ErrorKind, PendingSignIn, SavedSignIn, Session,
    SessionCheck, SignInEnded, SignInStore, SignInWay, UnconfirmedSignIn,
};
use craft_publish::oauth::{Pkce, form, parse_query};
use serde_json::{Value, json as value};
use std::io::{Read, Write};
use std::net::TcpStream;
use std::sync::{Arc, LazyLock, Mutex};
use std::time::Duration;

const CLIENT: &str = "test-app";
const CODE: &str = "needle-code";
pub(super) const TOKEN: &str = "/realm/token";
const REVOKE: &str = "/realm/revoke";
const KEYS: &str = "/realm/certs";
const DISCOVERY: &str = "/realm/.well-known/openid-configuration";
/// The stand-in's own time, which is the one a [`TestClock`] starts with.
const DATE: &str = "Wed, 23 Dec 2026 10:00:00 GMT";
const SAVED: &str = concat!(
    r#"craft-id:{"format":1,"id":"one","client":"test-app","resource":"https://artcraft.test/api","#,
    r#""access":"needle-access-0","refresh":"needle-refresh-0","refresh_state":"ready","turn":0,"from":1,"ends":2}"#,
);

static KEY: LazyLock<RsaKeyPair> = LazyLock::new(|| RsaKeyPair::generate(KeySize::Rsa2048).unwrap());

type Change<T> = Box<dyn Fn(&mut T) + Send + Sync>;

/// What the stand-in knows and does.
#[derive(Default)]
struct State {
    challenge: String,
    nonce: String,
    /// The number of the tokens that work, while the session is open.
    open: Option<u32>,
    /// How many seconds an access token lasts, in place of 300.
    life: Option<u64>,
    /// Changes the claims of the ID token.
    claims: Option<Change<Value>>,
    /// Changes the whole ID token.
    id_token: Option<Change<String>>,
    /// The next answer of the token or the revocation endpoint.
    instead: Option<Reply>,
    discovery: Option<Reply>,
    before_code: Option<Box<dyn FnOnce() + Send>>,
    /// Runs at the next request for the keys, which fails.
    no_keys: Option<Box<dyn FnOnce() + Send>>,
}

pub(super) struct Id {
    server: Server,
    clock: Arc<TestClock>,
    store: Arc<TestStore>,
    state: Arc<Mutex<State>>,
}

impl Id {
    pub(super) fn new() -> Self {
        Self::with(TestStore::default())
    }

    fn with(store: TestStore) -> Self {
        let state = Arc::new(Mutex::new(State::default()));
        let known = Arc::clone(&state);
        let server = Server::start(move |request| answer(request, &mut known.lock().unwrap()));
        Self { server, clock: Arc::default(), store: Arc::new(store), state }
    }

    /// An app that signs in `way`.
    fn app(&self, way: SignInWay) -> ArtCraftAccount {
        self.app_with(way, |_| {})
    }

    pub(super) fn client(&self) -> CraftIdClient {
        let mut client = CraftIdClient::new("Test <App>", CLIENT, "/back/here", "https://artcraft.test/api", self.store.clone());
        client.issuer = format!("{}/realm", self.server.url);
        client.scopes = vec!["pictures".to_owned()];
        client
    }

    fn app_with(&self, way: SignInWay, change: impl FnOnce(&mut CraftIdClient)) -> ArtCraftAccount {
        let mut client = self.client();
        change(&mut client);
        let mut config = AccountConfig::new(self.server.url.as_str());
        config.clock = self.clock.clone();
        config.sign_in = way;
        config.craft_id = Some(client);
        ArtCraftAccount::new(config).unwrap()
    }

    /// Signs in with a browser that approves.
    fn sign_in(&self) -> Result<UnconfirmedSignIn, SignInEnded> {
        let request = self.app(SignInWay::CraftId).start_sign_in().unwrap();
        self.come_back(request, approve).0
    }

    /// Goes on with `request` while a browser comes back with the query that `query` makes of the
    /// state and the issuer. Gives the page too.
    fn come_back(&self, request: PendingSignIn, query: impl Fn(&str, &str) -> String) -> (Result<UnconfirmedSignIn, SignInEnded>, String) {
        let browser = self.browser(&request, query);
        let ended = request.wait(&CancelToken::new(), &mut |_| {});
        (ended, browser.join().unwrap())
    }

    fn browser(&self, request: &PendingSignIn, query: impl Fn(&str, &str) -> String) -> std::thread::JoinHandle<String> {
        let asked = Asked::read(request);
        {
            let mut state = self.state.lock().unwrap();
            state.challenge = asked.get("code_challenge");
            state.nonce = asked.get("nonce");
        }
        let query = query(&asked.get("state"), &format!("{}/realm", self.server.url));
        let redirect = asked.get("redirect_uri");
        std::thread::spawn(move || browse(&redirect, &query))
    }

    /// A saved Craft ID session, and the app that has it.
    pub(super) fn signed_in(&self) -> (ArtCraftAccount, Session) {
        self.sign_in().unwrap().confirm(&*self.store).unwrap();
        (self.app(SignInWay::CraftId), Session::load(&*self.store).unwrap().unwrap())
    }

    pub(super) fn asked(&self, path: &str) -> usize {
        self.server.recorded().iter().filter(|request| request.path == path).count()
    }

    fn is_open(&self) -> bool {
        self.state.lock().unwrap().open.is_some()
    }

    /// Later than the end of every access token given out so far.
    fn six_minutes_later(&self) {
        self.clock.pause(Duration::from_secs(360), None);
    }

    pub(super) fn next_answer(&self, reply: Reply) {
        self.state.lock().unwrap().instead = Some(reply);
    }
}

fn approve(state: &str, issuer: &str) -> String {
    form(&[("code", CODE), ("state", state), ("iss", issuer)])
}

/// The fields of the link that the browser opens.
struct Asked(Vec<(String, String)>);

impl Asked {
    fn read(request: &PendingSignIn) -> Self {
        Self(parse_query(request.link().expose().split_once('?').unwrap().1).unwrap())
    }

    fn get(&self, name: &str) -> String {
        self.0.iter().find(|(key, _)| key == name).unwrap().1.clone()
    }
}

/// What a browser does with a redirect. Gives the page.
fn browse(redirect: &str, query: &str) -> String {
    let (host, path) = redirect.strip_prefix("http://").unwrap().split_once('/').unwrap();
    let mut stream = TcpStream::connect(host).unwrap();
    write!(stream, "GET /{path}?{query} HTTP/1.1\r\nHost: {host}\r\n\r\n").unwrap();
    let mut page = String::new();
    // A canceled wait closes the connection without a page.
    let _ = stream.read_to_string(&mut page);
    page
}

fn answer(request: &Recorded, state: &mut State) -> Reply {
    let issuer = format!("http://{}/realm", request.header("host").unwrap());
    let fields = parse_query(&request.body_text()).unwrap_or_default();
    let field = |name: &str| fields.iter().find(|(key, _)| key == name).map(|(_, value)| value.as_str());
    let bearer = state.open.map(|turn| format!("Bearer needle-access-{turn}"));
    let known = request.header("session") == Some(SESSION) || (bearer.is_some() && request.header("authorization") == bearer.as_deref());
    if matches!(request.path.as_str(), TOKEN | REVOKE)
        && let Some(reply) = state.instead.take()
    {
        return reply;
    }
    match request.path.as_str() {
        DISCOVERY => state.discovery.take().unwrap_or_else(|| {
            json(
                &value!({
                    "issuer": issuer,
                    "authorization_endpoint": format!("{issuer}/auth"),
                    "token_endpoint": format!("{issuer}/token"),
                    "revocation_endpoint": format!("{issuer}/revoke"),
                    "jwks_uri": format!("{issuer}/certs"),
                })
                .to_string(),
            )
        }),
        KEYS => {
            if let Some(before) = state.no_keys.take() {
                before();
                return status(500);
            }
            // The DER form of a 2048-bit key: a sequence of the 256 bytes of n, and e, which is 65537.
            let key = KEY.public_key().as_ref();
            assert_eq!((key.len(), &key[key.len() - 5..]), (270, &[2, 3, 1, 0, 1][..]));
            let (n, e) = (URL_SAFE_NO_PAD.encode(&key[9..265]), URL_SAFE_NO_PAD.encode(&key[267..]));
            json(&value!({"keys": [{"kty": "RSA", "use": "sig", "alg": "RS256", "kid": "one", "n": n, "e": e}]}).to_string())
        }
        TOKEN if field("client_id") == Some(CLIENT) && field("resource") == Some("https://artcraft.test/api") => match field("grant_type") {
            Some("authorization_code") if field("code") == Some(CODE) && proves(field("code_verifier"), &state.challenge) => {
                if let Some(before) = state.before_code.take() {
                    before();
                }
                state.open = Some(0);
                tokens(0, state.life, Some(id_token(&issuer, state)))
            }
            Some("refresh_token") => {
                // A spent token ends the session, as a stolen one would.
                let newest = |turn: &u32| field("refresh_token") == Some(format!("needle-refresh-{turn}").as_str());
                state.open = state.open.filter(newest).map(|turn| turn + 1);
                state.open.map_or_else(|| Reply::Json(400, r#"{"error":"invalid_grant"}"#.to_owned()), |turn| tokens(turn, state.life, None))
            }
            _ => Reply::Json(400, r#"{"error":"invalid_grant"}"#.to_owned()),
        },
        REVOKE => {
            state.open = state.open.filter(|turn| field("token") != Some(format!("needle-refresh-{turn}").as_str()));
            Reply::JsonWith(200, Vec::new(), String::new())
        }
        "/v1/login_challenges/create" => created(&link(APPROVAL)),
        "/v1/login_challenges/poll" => approved(),
        CHECK if known => signed_in("mira"),
        CREDITS if known => json(r#"{"success":true,"free_credits":0,"monthly_credits":312,"banked_credits":200,"sum_total_credits":512}"#),
        LOGOUT if known => json(r#"{"success":true}"#),
        _ => status(401),
    }
}

fn proves(verifier: Option<&str>, challenge: &str) -> bool {
    verifier.and_then(Pkce::from_verifier).is_some_and(|pkce| pkce.challenge() == challenge)
}

fn tokens(turn: u32, life: Option<u64>, id_token: Option<String>) -> Reply {
    let mut body = value!({
        "access_token": format!("needle-access-{turn}"),
        "refresh_token": format!("needle-refresh-{turn}"),
        "token_type": "Bearer",
        "expires_in": life.unwrap_or(300),
        "scope": "openid offline_access pictures",
    });
    if let Some(id_token) = id_token {
        body["id_token"] = id_token.into();
    }
    Reply::JsonWith(200, vec![("Date", DATE.to_owned())], body.to_string())
}

fn id_token(issuer: &str, state: &State) -> String {
    let mut claims = value!({"iss": issuer, "aud": CLIENT, "sub": "person-1", "nonce": state.nonce, "iat": START, "exp": START + 300});
    if let Some(change) = &state.claims {
        change(&mut claims);
    }
    let mut token = signed(&KEY, r#"{"alg":"RS256","kid":"one"}"#, &claims);
    if let Some(change) = &state.id_token {
        change(&mut token);
    }
    token
}

fn signed(key: &RsaKeyPair, header: &str, claims: &Value) -> String {
    let message = format!("{}.{}", URL_SAFE_NO_PAD.encode(header), URL_SAFE_NO_PAD.encode(claims.to_string()));
    let mut signature = vec![0; key.public_modulus_len()];
    key.sign(&RSA_PKCS1_SHA256, &SystemRandom::new(), message.as_bytes(), &mut signature).unwrap();
    format!("{message}.{}", URL_SAFE_NO_PAD.encode(signature))
}

fn failed_kind(ended: &SignInEnded) -> Option<ErrorKind> {
    match &ended.reason {
        EndReason::Failed(error) => Some(error.kind),
        _ => None,
    }
}

#[test]
fn a_sign_in_with_craft_id_gives_the_account_of_the_website() {
    let id = Id::new();
    let request = id.app(SignInWay::CraftId).start_sign_in().unwrap();
    assert_eq!((request.way(), request.code()), (SignInWay::CraftId, String::new()));
    let asked = Asked::read(&request);
    assert_eq!((asked.get("code_challenge_method"), asked.get("prompt")), ("S256".to_owned(), "consent".to_owned()));
    assert_eq!(asked.get("scope"), "openid offline_access pictures");
    assert!(asked.get("redirect_uri").starts_with("http://127.0.0.1:") && asked.get("redirect_uri").ends_with("/back/here"));

    let (found, page) = id.come_back(request, |state, issuer| form(&[("code", CODE), ("state", state), ("iss", issuer)]));
    assert!(page.starts_with("HTTP/1.1 200") && page.contains("Go back to Test &lt;App&gt;"), "{page}");
    let found = found.unwrap();
    assert_eq!((found.account().id.as_str(), found.account().username.as_str()), ("user_1", "mira"));
    assert!(Session::load(&*id.store).unwrap().is_none(), "nothing is saved before the person confirms");
    found.confirm(&*id.store).unwrap();

    let session = Session::load(&*id.store).unwrap().unwrap();
    assert_eq!(session.way(), SignInWay::CraftId);
    assert_eq!(id.app(SignInWay::CraftId).credits(&session).unwrap().total, 512);
    for request in id.server.recorded() {
        assert!(request.header("session").is_none() && !request.path.contains("needle"), "{}", request.path);
        let to_artcraft = request.path.starts_with("/v1/");
        assert_eq!(request.header("authorization").is_some(), to_artcraft, "{}", request.path);
    }
    let shown = format!("{session:?}");
    assert!(!shown.contains("needle"), "{shown}");
}

#[test]
fn a_saved_sign_in_goes_on_after_the_app_switches_to_the_other_way() {
    let id = Id::new();
    let (_, session) = id.signed_in();
    let website = id.app(SignInWay::Website);
    assert_eq!(website.credits(&session).unwrap().total, 512);

    // The next sign-in goes through the website and ends the Craft ID session.
    let request = website.start_sign_in().unwrap();
    assert_eq!((request.way(), request.link().expose()), (SignInWay::Website, link(APPROVAL).as_str()));
    let confirmed = request.wait(&CancelToken::new(), &mut |_| {}).unwrap().confirm(&*id.store).unwrap();
    assert!(confirmed.replaced.is_none() && !id.is_open());

    // And back: the session of the website works in an app that signs in with Craft ID.
    let session = Session::load(&*id.store).unwrap().unwrap();
    assert_eq!(session.way(), SignInWay::Website);
    assert_eq!(id.app(SignInWay::CraftId).credits(&session).unwrap().total, 512);
    id.sign_in().unwrap().confirm(&*id.store).unwrap();
    assert_eq!(id.asked(LOGOUT), 1);
    assert_eq!(Session::load(&*id.store).unwrap().unwrap().way(), SignInWay::CraftId);
}

#[test]
fn an_app_without_a_registration_does_not_start_or_use_craft_id() {
    let id = Id::new();
    let (_, session) = id.signed_in();
    let mut config = AccountConfig::new(id.server.url.as_str());
    config.sign_in = SignInWay::CraftId;
    let app = ArtCraftAccount::new(config).unwrap();
    let before = id.server.count();
    assert_eq!(app.start_sign_in().unwrap_err().kind, ErrorKind::Internal);
    assert_eq!(app.check_session(&session).unwrap_err().kind, ErrorKind::Internal);
    assert_eq!(app.sign_out(&*id.store).unwrap_err().error.kind, ErrorKind::Internal);
    assert_eq!(id.server.count(), before);
    assert!(Session::load(&*id.store).unwrap().is_some(), "the sign-in stays for the apps that can use it");
}

#[test]
fn a_test_service_and_the_real_craft_id_are_not_used_together() {
    let store = Arc::new(TestStore::default());
    let client = CraftIdClient::new("App", CLIENT, "/back", "https://artcraft.test/api", store);
    let mut here = client.clone();
    here.issuer = "http://127.0.0.1:9/realm".to_owned();
    let mut other = client.clone();
    other.issuer = "https://id.example/realm".to_owned();
    let local = || AccountConfig::new("http://127.0.0.1:9");
    for (mut config, client, fits) in [
        (AccountConfig::default(), client.clone(), true),
        (AccountConfig::default(), here.clone(), false),
        (AccountConfig::default(), other.clone(), false),
        (local(), here, true),
        (local(), client, false),
        (local(), other, false),
    ] {
        let issuer = client.issuer.clone();
        config.craft_id = Some(client);
        assert_eq!(ArtCraftAccount::new(config).is_ok(), fits, "{issuer}");
    }
}

#[test]
fn a_registration_with_a_bad_client_id_resource_or_scope_is_refused() {
    let id = Id::new();
    let changes: [fn(&mut CraftIdClient); 3] = [
        |client| client.client_id = String::new(),
        |client| client.resource = "one\ntwo".to_owned(),
        |client| client.scopes = vec!["one two".to_owned()],
    ];
    for change in changes {
        let mut config = AccountConfig::new(id.server.url.as_str());
        let mut client = id.client();
        change(&mut client);
        config.craft_id = Some(client);
        assert_eq!(ArtCraftAccount::new(config).unwrap_err().kind, ErrorKind::InvalidRequest);
    }
    assert_eq!(id.server.count(), 0);
}

#[test]
fn failed_discovery_can_be_tried_again() {
    for reply in [status(404), json("{")] {
        let id = Id::new();
        id.state.lock().unwrap().discovery = Some(reply);
        let app = id.app(SignInWay::CraftId);
        assert_eq!(app.start_sign_in().unwrap_err().kind, ErrorKind::Provider);
        assert!(app.start_sign_in().is_ok());
        assert_eq!(id.asked(DISCOVERY), 2);
    }
}

#[test]
fn an_access_token_that_ended_is_renewed_once_for_all_apps() {
    let id = Id::new();
    let (app, session) = id.signed_in();
    let other = Session::load(&*id.store).unwrap().unwrap();
    let renewals = || id.asked(TOKEN) - 1;
    app.credits(&session).unwrap();
    assert_eq!(renewals(), 0);

    id.six_minutes_later();
    app.credits(&session).unwrap();
    app.credits(&session.clone()).unwrap();
    assert_eq!(renewals(), 1);
    // The second app read the store before the renewal, and has the spent token.
    id.app(SignInWay::Website).credits(&other).unwrap();
    assert_eq!(renewals(), 1);
    assert!(id.store.held().unwrap().contains("needle-refresh-1"));

    id.six_minutes_later();
    id.app(SignInWay::CraftId).credits(&other).unwrap();
    app.credits(&session).unwrap();
    assert_eq!(renewals(), 2);
    assert!(id.is_open());
}

#[test]
fn a_renewal_that_cannot_be_saved_does_not_spend_a_token_twice() {
    for renew_again in [false, true] {
        // The store refuses the first mark and both writes of the new tokens.
        let id = Id::with(TestStore::default().writes(&[false, true, false, false, true, true]));
        let (app, session) = id.signed_in();
        id.six_minutes_later();
        let error = app.credits(&session).unwrap_err();
        assert_eq!((error.kind, id.asked(TOKEN)), (ErrorKind::Storage, 1));
        assert!(!error.message.contains("needle"), "{error}");
        app.credits(&session).unwrap();
        assert_eq!(id.store.writes_left(), 0);
        assert!(id.store.held().unwrap().contains("needle-refresh-0"));

        // Another app has only the old token. It leaves the saved sign-in when it cannot end it.
        let asked = id.asked(TOKEN);
        let loaded = Session::load(&*id.store).unwrap().unwrap();
        let second_app = id.app(SignInWay::Website);
        assert_eq!(second_app.check_session(&loaded).unwrap_err().kind, ErrorKind::Storage);
        assert_eq!(id.asked(TOKEN), asked);
        let failed = second_app.sign_out(&*id.store).unwrap_err();
        assert_eq!((failed.ended, failed.error.kind), (false, ErrorKind::Storage));
        assert!(id.is_open() && id.store.held().is_some());

        if renew_again {
            id.six_minutes_later();
            app.credits(&loaded).unwrap();
            assert!(id.store.held().unwrap().contains("needle-refresh-2"));
        }
        app.sign_out(&*id.store).unwrap();
        assert!(!id.is_open() && id.store.held().is_none());
    }
}

/// The store keeps the mark that the token was sent, although it can go out again.
#[test]
fn a_mark_the_store_could_not_take_back_does_not_end_the_renewals() {
    // The reads and writes that fail, and how often the token was sent by then.
    let faults: [(&[bool], &[bool], usize); 2] = [
        // Craft ID answers that it is busy, and the store refuses the state from before.
        (&[], &[false, true], 1),
        // The mark cannot be read back, and the store refuses the state from before.
        (&[false, true], &[false, true], 0),
    ];
    for (reads, writes, sent) in faults {
        let id = Id::new();
        let (app, session) = id.signed_in();
        id.six_minutes_later();
        id.next_answer(status(429));
        id.store.answer_next(reads, writes);
        app.credits(&session).unwrap_err();
        assert_eq!((id.asked(TOKEN) - 1, id.store.writes_left()), (sent, 0));
        assert!(id.store.held().unwrap().contains(r#""refresh_state":"sent""#));

        // Another app cannot tell whether the token was used, and does not send it.
        let loaded = Session::load(&*id.store).unwrap().unwrap();
        assert_eq!(id.app(SignInWay::Website).credits(&loaded).unwrap_err().kind, ErrorKind::Storage);
        assert_eq!(id.asked(TOKEN) - 1, sent);

        // The store takes neither the next mark nor the state from before.
        id.state.lock().unwrap().instead = None;
        id.store.answer_next(&[], &[true, true]);
        app.credits(&session).unwrap_err();
        assert_eq!((id.asked(TOKEN) - 1, id.store.writes_left()), (sent, 0));

        app.credits(&session).unwrap();
        assert_eq!(id.asked(TOKEN) - 1, sent + 1);
        assert!(id.is_open() && id.store.held().unwrap().contains("needle-refresh-1"));
    }
}

/// The first app has a state from before its own mark. The mark in the store by then is of another renewal.
#[test]
fn a_mark_of_another_renewal_is_not_taken_back() {
    let id = Id::new();
    let (app, session) = id.signed_in();
    id.six_minutes_later();
    // The mark and the state from before are written, and neither can be read back.
    id.store.answer_next(&[false, true, true], &[]);
    app.credits(&session).unwrap_err();
    assert_eq!(id.asked(TOKEN) - 1, 0);

    // The second app uses the token, and the store refuses the new ones.
    let loaded = Session::load(&*id.store).unwrap().unwrap();
    let second_app = id.app(SignInWay::CraftId);
    id.store.answer_next(&[], &[false, true, true]);
    second_app.credits(&loaded).unwrap();
    assert_eq!((id.asked(TOKEN) - 1, id.store.writes_left()), (1, 0));

    assert_eq!(app.credits(&session).unwrap_err().kind, ErrorKind::Storage);
    assert_eq!(id.asked(TOKEN) - 1, 1);
    assert!(id.is_open());
}

#[test]
fn renewal_sends_nothing_when_the_mark_cannot_be_read_back() {
    let mut store = TestStore::default();
    store.shadow = Some(SAVED);
    let id = Id::with(store);
    let session = Session::load(&*id.store).unwrap().unwrap();
    let app = id.app(SignInWay::CraftId);
    assert_eq!(app.credits(&session).unwrap_err().kind, ErrorKind::Storage);
    assert_eq!(id.asked(TOKEN), 0);
}

/// A store that repeats one token, not the whole text it was given.
#[test]
fn an_error_of_the_store_shows_neither_token() {
    struct Repeats;
    impl SignInStore for Repeats {
        fn get(&self) -> Result<Option<SavedSignIn>, Error> {
            Ok(None)
        }
        fn set(&self, saved: &SavedSignIn) -> Result<(), Error> {
            let tokens = saved.session.expose().split('"').filter(|part| part.starts_with("needle"));
            Err(Error::new(ErrorKind::Storage, format!("no room for {}", tokens.collect::<Vec<_>>().join(" and "))))
        }
        fn delete(&self) -> Result<(), Error> {
            Ok(())
        }
        fn exclusive(&self, work: &mut dyn FnMut()) -> Result<(), Error> {
            work();
            Ok(())
        }
    }
    let id = Id::new();
    let failed = id.sign_in().unwrap().confirm(&Repeats).unwrap_err();
    assert_eq!(failed.error.message, "no room for [hidden] and [hidden]");
    assert!(!id.is_open());
}

#[test]
fn an_app_with_its_own_registration_renews_and_ends_the_session_of_another() {
    let id = Id::new();
    let (_, session) = id.signed_in();
    let app = id.app_with(SignInWay::CraftId, |client| {
        client.client_id = "second-app".to_owned();
        client.resource = "https://artcraft.test/other".to_owned();
    });
    id.six_minutes_later();
    // The stand-in renews the tokens for the registration they were given to only.
    assert_eq!(app.credits(&session).unwrap().total, 512);
    app.sign_out(&*id.store).unwrap();
    assert!(!id.is_open());
}

/// The token is about to end, and nothing is saved that could be renewed.
#[test]
fn a_new_session_with_a_short_token_can_still_be_confirmed() {
    let id = Id::new();
    id.state.lock().unwrap().life = Some(20);
    let (app, session) = id.signed_in();
    assert_eq!(app.credits(&session).unwrap().total, 512);
}

#[test]
fn a_session_another_app_ended_is_signed_out_and_sends_no_token() {
    let id = Id::new();
    let (app, session) = id.signed_in();
    id.six_minutes_later();
    app.sign_out(&*id.store).unwrap();
    let asked = id.asked(TOKEN);
    assert_eq!(app.check_session(&session).unwrap(), SessionCheck::SignedOut);
    assert_eq!(app.credits(&session).unwrap_err().kind, ErrorKind::Auth);
    assert_eq!(id.asked(TOKEN), asked);

    // Craft ID itself ended this one.
    let (app, session) = id.signed_in();
    id.state.lock().unwrap().open = None;
    id.six_minutes_later();
    assert_eq!(app.check_session(&session).unwrap(), SessionCheck::SignedOut);
}

#[test]
fn a_renewal_without_an_answer_keeps_the_sign_in() {
    let id = Id::new();
    let (app, session) = id.signed_in();
    id.six_minutes_later();
    id.next_answer(status(503));
    assert_eq!(app.credits(&session).unwrap_err().kind, ErrorKind::Provider);
    assert_eq!(app.credits(&session).unwrap().total, 512);
}

#[test]
fn a_cut_off_renewal_leaves_sign_out_unsure_and_can_be_retried() {
    for renewed_at_server in [true, false] {
        let id = Id::new();
        let (app, session) = id.signed_in();
        id.six_minutes_later();
        if renewed_at_server {
            id.state.lock().unwrap().open = Some(1);
        }
        id.next_answer(cut_off());
        assert_eq!(app.credits(&session).unwrap_err().kind, ErrorKind::Network);

        if renewed_at_server {
            let failed = app.sign_out(&*id.store).unwrap_err();
            assert_eq!((failed.ended, failed.error.kind), (false, ErrorKind::Storage));
            assert_eq!(id.asked(REVOKE), 1);
            assert!(id.is_open() && id.store.held().is_some());

            assert_eq!(app.check_session(&session).unwrap(), SessionCheck::SignedOut);
        } else {
            assert_eq!(app.credits(&session).unwrap().total, 512);
        }
        app.sign_out(&*id.store).unwrap();
        assert!(!id.is_open() && id.store.held().is_none());
    }
}

#[test]
fn an_unreadable_renewal_success_leaves_sign_out_unsure() {
    for answer in ["{}", "{"] {
        let id = Id::new();
        let (app, session) = id.signed_in();
        id.six_minutes_later();
        id.state.lock().unwrap().open = Some(1);
        id.next_answer(json(answer));
        assert_eq!(app.credits(&session).unwrap_err().kind, ErrorKind::Provider);
        assert_eq!(saved_body(&id.store.held().unwrap())["refresh_state"], "unsure");
        let failed = app.sign_out(&*id.store).unwrap_err();
        assert_eq!((failed.ended, failed.error.kind), (false, ErrorKind::Storage));
        assert!(id.is_open() && id.store.held().is_some());
    }
}

fn saved_body(saved: &str) -> Value {
    serde_json::from_str(saved.strip_prefix("craft-id:").unwrap()).unwrap()
}

#[test]
fn only_an_absent_refresh_token_keeps_the_one_before() {
    for refresh in [None, Some(value!("")), Some(Value::Null)] {
        let id = Id::new();
        let (app, session) = id.signed_in();
        id.six_minutes_later();
        let mut answer = value!({"access_token": "needle-access-0", "token_type": "Bearer"});
        if let Some(ref refresh) = refresh {
            answer["refresh_token"] = refresh.clone();
        }
        id.next_answer(json(&answer.to_string()));
        let renewed = app.credits(&session);
        let saved = saved_body(&id.store.held().unwrap());
        assert_eq!(saved["refresh"], "needle-refresh-0");
        if refresh.is_none() {
            assert_eq!(renewed.unwrap().total, 512);
            assert_eq!(saved["turn"], 1);
        } else {
            assert_eq!(renewed.unwrap_err().kind, ErrorKind::Provider);
            assert_eq!(saved["turn"], 0);
        }
    }
}

#[test]
fn a_sign_out_ends_the_newest_token_and_a_failed_one_keeps_the_sign_in() {
    let id = Id::new();
    let (app, session) = id.signed_in();
    id.six_minutes_later();
    app.credits(&session).unwrap();
    id.next_answer(status(500));
    assert!(!app.sign_out(&*id.store).unwrap_err().ended);
    assert!(id.is_open() && id.store.held().is_some());

    app.sign_out(&*id.store).unwrap();
    assert!(!id.is_open() && id.store.held().is_none());
}

#[test]
fn a_sign_out_ends_the_session_even_if_the_store_no_longer_holds_it() {
    for newer in [None, Some(SESSION)] {
        let mut store = TestStore::holding(Some(SAVED)).writes(&[true]);
        store.lock = Lock::ChangesTo(newer);
        let id = Id::with(store);
        id.state.lock().unwrap().open = Some(0);

        id.app(SignInWay::CraftId).sign_out(&*id.store).unwrap();
        assert!(!id.is_open());
        assert_eq!(id.store.held().as_deref(), newer);
        assert_eq!(id.store.writes_left(), 1);
    }
}

#[test]
fn sign_out_reports_an_ended_session_when_the_store_cannot_delete_it() {
    let id = Id::with(TestStore::default().writes(&[false, true]));
    let (app, _) = id.signed_in();
    let failed = app.sign_out(&*id.store).unwrap_err();
    assert_eq!((failed.ended, failed.error.kind), (true, ErrorKind::Storage));
    assert!(!id.is_open() && id.store.held().is_some());
}

#[test]
fn a_failed_forget_hides_the_tokens_another_app_saved() {
    let id = Id::with(TestStore::default().writes(&[false, false, false, true]));
    let (app, old) = id.signed_in();
    let current = Session::load(&*id.store).unwrap().unwrap();
    id.six_minutes_later();
    app.credits(&current).unwrap();
    assert!(id.store.held().unwrap().contains("needle-refresh-1"));
    let error = ArtCraftAccount::forget(&old, &*id.store).unwrap_err();
    assert_eq!(error.kind, ErrorKind::Storage);
    assert!(!error.message.contains("needle"), "{error}");
}

#[test]
fn a_damaged_craft_id_sign_in_can_be_forgotten() {
    let saved = saved_body(SAVED);
    for (field, replacement) in [("format", Some(value!(2))), ("refresh_state", Some(value!("unknown"))), ("access", None)] {
        let mut damaged = saved.clone();
        if let Some(replacement) = replacement {
            damaged[field] = replacement;
        } else {
            damaged.as_object_mut().unwrap().remove(field);
        }
        let store = TestStore::holding(Some(&format!("craft-id:{damaged}")));
        let error = Session::load(&store).unwrap_err();
        assert_eq!(error.kind, ErrorKind::Damaged, "{field}");
        ArtCraftAccount::forget_unreadable(&error, &store).unwrap();
        assert!(store.held().is_none());
    }
}

#[test]
fn an_account_the_person_does_not_know_is_ended_at_craft_id() {
    let id = Id::new();
    let found = id.sign_in().unwrap();
    assert!(id.is_open());
    found.reject().unwrap();
    assert!(!id.is_open());
}

#[test]
fn an_id_token_for_something_else_ends_the_session() {
    let claim = |name: &'static str, to: Value| -> Change<Value> { Box::new(move |claims| claims[name] = to.clone()) };
    let wrong = [
        claim("iss", value!("http://127.0.0.1:9/realm")),
        claim("aud", value!("another-app")),
        claim("aud", value!([CLIENT, "another-app"])),
        claim("azp", value!("another-app")),
        claim("nonce", value!("another-sign-in")),
        claim("exp", value!(START - 3600)),
        claim("iat", value!("now")),
        Box::new(|claims| {
            claims["aud"] = value!([CLIENT, 1]);
            claims["azp"] = value!(CLIENT);
        }),
        claim("sub", value!("")),
    ];
    for change in wrong {
        let id = Id::new();
        id.state.lock().unwrap().claims = Some(change);
        let ended = id.sign_in().unwrap_err();
        assert_eq!(failed_kind(&ended), Some(ErrorKind::Provider));
        assert!(!id.is_open() && ended.still_open.is_none());
        assert_eq!(id.asked(CHECK), 0, "ArtCraft is not asked");
    }
}

#[test]
fn an_id_token_with_another_signature_ends_the_session() {
    let again = |header: &'static str, other_key: bool| -> Change<String> {
        let other = other_key.then(|| RsaKeyPair::generate(KeySize::Rsa2048).unwrap());
        Box::new(move |token| {
            let claims = URL_SAFE_NO_PAD.decode(token.split('.').nth(1).unwrap()).unwrap();
            *token = signed(other.as_ref().unwrap_or(&KEY), header, &serde_json::from_slice(&claims).unwrap());
        })
    };
    let wrong: [Change<String>; 5] = [
        again(r#"{"alg":"RS256","kid":"one"}"#, true),
        again(r#"{"alg":"none","kid":"one"}"#, false),
        again(r#"{"alg":"RS256","kid":"two"}"#, false),
        again(r#"{"alg":"RS256","kid":"one","crit":["exp"]}"#, false),
        Box::new(|token| token.truncate(token.rfind('.').unwrap() + 1)),
    ];
    for change in wrong {
        let id = Id::new();
        id.state.lock().unwrap().id_token = Some(change);
        assert_eq!(failed_kind(&id.sign_in().unwrap_err()), Some(ErrorKind::Provider));
        assert!(!id.is_open());
    }
}

#[test]
fn a_computer_with_a_wrong_date_can_sign_in() {
    let id = Id::new();
    id.clock.move_date(24 * 3600);
    let (app, session) = id.signed_in();
    assert_eq!(app.credits(&session).unwrap().total, 512);
}

#[test]
fn an_answer_without_the_access_that_was_asked_for_ends_the_session() {
    for scope in [value!("openid"), value!(null)] {
        let id = Id::new();
        let granted = value!({"access_token": "a", "refresh_token": "needle-refresh-0", "token_type": "Bearer", "scope": scope});
        id.state.lock().unwrap().open = Some(0);
        id.next_answer(json(&granted.to_string()));
        let ended = id.sign_in().unwrap_err();
        assert_eq!(failed_kind(&ended), Some(ErrorKind::Provider));
        assert_eq!(id.asked("/realm/certs"), 0);
        assert!(!id.is_open());
    }
}

#[test]
fn an_answer_with_a_zero_token_lifetime_ends_the_session() {
    let id = Id::new();
    id.state.lock().unwrap().life = Some(0);
    let ended = id.sign_in().unwrap_err();
    assert_eq!(failed_kind(&ended), Some(ErrorKind::Provider));
    assert!(!ended.maybe_open && !id.is_open());
    assert_eq!(id.asked(REVOKE), 1);
}

#[test]
fn a_lost_answer_about_the_code_is_reported_and_not_asked_for_again() {
    for reply in [cut_off(), json("{}")] {
        let id = Id::new();
        id.next_answer(reply);
        let ended = id.sign_in().unwrap_err();
        assert!(failed_kind(&ended).is_some() && ended.maybe_open);
        assert_eq!(id.asked(TOKEN), 1);
        assert_eq!(id.asked(REVOKE), 0);
    }
}

#[test]
fn only_the_answer_to_this_sign_in_ends_the_wait() {
    let start = |id: &Id| id.app(SignInWay::CraftId).start_sign_in().unwrap();

    let id = Id::new();
    let (ended, page) = id.come_back(start(&id), |state, _| form(&[("error", "access_denied"), ("state", state)]));
    assert_eq!(ended.unwrap_err().reason, EndReason::Declined);
    assert!(page.contains("You are not signed in"), "{page}");

    let refused = |query: &dyn Fn(&str, &str) -> String| {
        let id = Id::new();
        let ended = id.come_back(start(&id), query).0.unwrap_err();
        assert_eq!(failed_kind(&ended), Some(ErrorKind::Provider));
        assert_eq!(id.asked(TOKEN), 0, "no code was used");
    };
    refused(&|state, _| form(&[("code", CODE), ("state", state), ("iss", "https://id.example/realm")]));
    refused(&|state, _| form(&[("code", CODE), ("state", state)]));
    refused(&|state, issuer| form(&[("code", CODE), ("code", "other"), ("state", state), ("iss", issuer)]));
    refused(&|state, issuer| form(&[("error", "server_error"), ("code", CODE), ("state", state), ("iss", issuer)]));

    // Another program guesses, and then the browser comes.
    let id = Id::new();
    let request = start(&id);
    let redirect = Asked::read(&request).get("redirect_uri");
    let guess = std::thread::spawn(move || browse(&redirect, "code=stolen&state=guessed"));
    let (found, _) = id.come_back(request, |state, issuer| form(&[("code", CODE), ("state", state), ("iss", issuer)]));
    assert_eq!(found.unwrap().account().username, "mira");
    drop(guess.join());
}

#[test]
fn a_cancel_and_the_end_of_the_time_stop_the_wait_for_the_browser() {
    let id = Id::new();
    let request = id.app(SignInWay::CraftId).start_sign_in().unwrap();
    let cancel = CancelToken::new();
    cancel.cancel();
    assert_eq!(request.wait(&cancel, &mut |_| {}).unwrap_err().reason, EndReason::Cancelled);

    let request = id.app(SignInWay::CraftId).start_sign_in().unwrap();
    id.clock.pause(request.time_left(), None);
    assert_eq!(request.wait(&CancelToken::new(), &mut |_| {}).unwrap_err().reason, EndReason::Expired);
    assert_eq!(id.asked(TOKEN), 0);
}

#[test]
fn a_cancel_during_the_code_request_ends_the_session() {
    let id = Id::new();
    let request = id.app(SignInWay::CraftId).start_sign_in().unwrap();
    let (arrived, request_sent) = std::sync::mpsc::channel();
    let (cancelled, can_answer) = std::sync::mpsc::channel();
    let limit = Duration::from_secs(5);
    id.state.lock().unwrap().before_code = Some(Box::new(move || {
        arrived.send(()).unwrap();
        can_answer.recv_timeout(limit).unwrap();
    }));
    let cancel = CancelToken::new();
    let stop = cancel.clone();
    let person = std::thread::spawn(move || {
        request_sent.recv_timeout(limit).unwrap();
        stop.cancel();
        cancelled.send(()).unwrap();
    });
    let browser = id.browser(&request, approve);
    let ended = request.wait(&cancel, &mut |_| {}).unwrap_err();
    person.join().unwrap();
    browser.join().unwrap();
    assert_eq!(ended.reason, EndReason::Cancelled);
    assert!(!id.is_open() && ended.still_open.is_none());
    assert_eq!((id.asked(KEYS), id.asked(REVOKE)), (0, 1), "the session ends before its keys are asked for");
}

#[test]
fn a_cancel_stops_the_attempts_to_read_the_keys() {
    let id = Id::new();
    let request = id.app(SignInWay::CraftId).start_sign_in().unwrap();
    let cancel = CancelToken::new();
    let stop = cancel.clone();
    id.state.lock().unwrap().no_keys = Some(Box::new(move || stop.cancel()));
    let browser = id.browser(&request, approve);
    let ended = request.wait(&cancel, &mut |_| {}).unwrap_err();
    browser.join().unwrap();
    assert_eq!(ended.reason, EndReason::Cancelled);
    assert_eq!((id.asked(KEYS), id.asked(REVOKE), id.is_open()), (1, 1, false));
}
