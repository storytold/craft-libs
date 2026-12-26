//! The stand-in account service. It answers the four sign-in routes and the balance, and knows
//! whether the session it gave out is still open.
use crate::server::{Recorded, Reply, Server};
use craft_artcraft_account::{AccountConfig, ArtCraftAccount, CancelToken, Clock, SignInEnded, UnconfirmedSignIn, WaitState};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

pub const SESSION: &str = "needle-session.signed_value";
pub const DEVICE: &str = "needle-device-0123456789abcdefghijklmnopqrs";
pub const APPROVAL: &str = "needle-approval-0123456789abcdefghijklmnopq";

const CREATE: &str = "/v1/login_challenges/create";
const POLL: &str = "/v1/login_challenges/poll";
pub const CHECK: &str = "/v1/session";
pub const LOGOUT: &str = "/v1/logout";
pub const CREDITS: &str = "/v1/credits/namespace/artcraft";

type Answer = Box<dyn FnOnce() -> Reply + Send>;

/// The date when a [`TestClock`] starts, in Unix seconds: 2026-12-23 10:00.
pub const START: u64 = 1_798_020_000;

/// Time that moves only when the code under test pauses, or when a test moves the date.
pub struct TestClock {
    now: Mutex<Duration>,
    /// Added to `now`, in seconds.
    date: Mutex<i64>,
}

impl Default for TestClock {
    fn default() -> Self {
        Self { now: Mutex::default(), date: Mutex::new(START.cast_signed()) }
    }
}

impl TestClock {
    /// Moves the date alone, as while the computer sleeps or when its clock is set.
    #[cfg(feature = "generate")]
    pub fn move_date(&self, seconds: i64) {
        *self.date.lock().unwrap() += seconds;
    }
}

impl Clock for TestClock {
    fn now(&self) -> Duration {
        *self.now.lock().unwrap()
    }

    fn pause(&self, time: Duration, cancel: Option<&CancelToken>) {
        if !cancel.is_some_and(CancelToken::is_cancelled) {
            *self.now.lock().unwrap() += time;
        }
    }

    fn date(&self) -> SystemTime {
        SystemTime::UNIX_EPOCH + Duration::from_secs(self.date.lock().unwrap().unsigned_abs()) + self.now()
    }
}

/// Answers waiting to be given, per route. A route with none left gives its usual answer.
#[derive(Default)]
struct Script(Mutex<Vec<(&'static str, VecDeque<Answer>)>>);

impl Script {
    fn next(&self, path: &str) -> Option<Answer> {
        let mut routes = self.0.lock().unwrap();
        let (_, answers) = routes.iter_mut().find(|(route, _)| *route == path)?;
        answers.pop_front()
    }
}

pub struct Fake {
    pub server: Server,
    pub clock: Arc<TestClock>,
    pub account: ArtCraftAccount,
    script: Arc<Script>,
    open: Arc<AtomicBool>,
    ended: Arc<Mutex<Vec<String>>>,
}

impl Fake {
    pub fn new() -> Self {
        Self::with(|_| {})
    }

    /// With settings of its own.
    pub fn with(change: impl FnOnce(&mut AccountConfig)) -> Self {
        let script = Arc::new(Script::default());
        let open = Arc::new(AtomicBool::new(false));
        let ended = Arc::new(Mutex::new(Vec::new()));
        let (answers, is_open, log) = (Arc::clone(&script), Arc::clone(&open), Arc::clone(&ended));
        let server = Server::start(move |request| answer(request, &answers, &is_open, &log));
        let clock = Arc::new(TestClock::default());
        let mut config = AccountConfig::new(server.url.as_str());
        config.clock = clock.clone();
        change(&mut config);
        Self { account: ArtCraftAccount::new(config).unwrap(), server, clock, script, open, ended }
    }

    /// The next answer of `path`, made when the request arrives.
    pub fn then(self, path: &'static str, answer: impl FnOnce() -> Reply + Send + 'static) -> Self {
        let mut routes = self.script.0.lock().unwrap();
        match routes.iter_mut().find(|(route, _)| *route == path) {
            Some((_, answers)) => answers.push_back(Box::new(answer)),
            None => routes.push((path, VecDeque::from([Box::new(answer) as Answer]))),
        }
        drop(routes);
        self
    }

    pub fn poll(self, answer: impl FnOnce() -> Reply + Send + 'static) -> Self {
        self.then(POLL, answer)
    }

    pub fn create(self, answer: impl FnOnce() -> Reply + Send + 'static) -> Self {
        self.then(CREATE, answer)
    }

    /// Loses the answers to the next three attempts to end a session, which is all there are.
    pub fn without_sign_out(mut self) -> Self {
        for _ in 0..3 {
            self = self.then(LOGOUT, cut_off);
        }
        self
    }

    pub fn asked(&self, path: &str) -> usize {
        self.server.recorded().iter().filter(|r| r.path == path).count()
    }

    pub fn started(&self) -> usize {
        self.asked(CREATE)
    }

    pub fn polled(&self) -> usize {
        self.asked(POLL)
    }

    /// A session was given out and has not been ended.
    pub fn session_open(&self) -> bool {
        self.open.load(Ordering::SeqCst)
    }

    /// The sessions that were signed out, in order.
    pub fn ended(&self) -> Vec<String> {
        self.ended.lock().unwrap().clone()
    }

    pub fn sign_in(&self) -> Result<UnconfirmedSignIn, SignInEnded> {
        self.sign_in_with(&CancelToken::new(), &mut |_| {})
    }

    pub fn sign_in_with(&self, cancel: &CancelToken, on_change: &mut dyn FnMut(WaitState)) -> Result<UnconfirmedSignIn, SignInEnded> {
        self.account.start_sign_in().unwrap().wait(cancel, on_change)
    }
}

fn answer(request: &Recorded, script: &Script, open: &AtomicBool, ended: &Mutex<Vec<String>>) -> Reply {
    let holds_session = request.header("session") == Some(SESSION);
    let reply = match script.next(&request.path) {
        Some(answer) => answer(),
        None => match request.path.as_str() {
            CREATE => created(&link(APPROVAL)),
            POLL if request.body_json()["device_token"] == DEVICE => approved(),
            CHECK if holds_session => signed_in("mira"),
            LOGOUT => json(r#"{"success":true}"#),
            CREDITS if holds_session => {
                json(r#"{"success":true,"free_credits":0,"monthly_credits":312,"banked_credits":200,"sum_total_credits":512}"#)
            }
            _ => status(401),
        },
    };
    if let Reply::Json(200, body) | Reply::JsonWith(200, _, body) = &reply {
        if request.path == POLL && body.contains(SESSION) {
            open.store(true, Ordering::SeqCst);
        }
        if request.path == LOGOUT {
            let session = request.header("session").unwrap_or_default();
            ended.lock().unwrap().push(session.to_owned());
            if holds_session {
                open.store(false, Ordering::SeqCst);
            }
        }
    }
    reply
}

pub fn json(body: &str) -> Reply {
    Reply::Json(200, body.to_owned())
}

/// The server's error body.
pub fn status(code: u16) -> Reply {
    Reply::Json(code, format!(r#"{{"success":false,"error_code":{code},"error_code_str":null}}"#))
}

/// Too many requests, with the seconds the server asks to wait.
pub fn busy(seconds: &str) -> Reply {
    Reply::JsonWith(429, vec![("Retry-After", seconds.to_owned())], "{}".to_owned())
}

/// An answer whose end never arrives.
pub fn cut_off() -> Reply {
    Reply::Raw(b"HTTP/1.1 200 OK\r\nContent-Length: 900\r\n\r\n{\"success\":tr".to_vec())
}

pub fn link(token: &str) -> String {
    format!("https://app.getartcraft.com/login/desktop#approval_token={token}")
}

pub fn created_body(link: &str) -> String {
    format!(
        r#"{{"success":true,"device_token":"{DEVICE}","verification_url":"{link}","confirmation_code":"BCDFGHJK","expires_at":"2026-12-23T10:20:00Z","poll_interval_seconds":5}}"#
    )
}

/// A request that lasts 20 minutes by the server's clock.
pub fn created(link: &str) -> Reply {
    created_at("Wed, 23 Dec 2026 10:00:00 GMT", link)
}

pub fn created_at(date: &str, link: &str) -> Reply {
    Reply::JsonWith(200, vec![("Date", date.to_owned())], created_body(link))
}

pub fn state(status: &str, failure: &str) -> Reply {
    let body = serde_json::json!({
        "success": true,
        "status": status,
        "maybe_failure_type": Some(failure).filter(|f| !f.is_empty()),
    });
    Reply::Json(200, body.to_string())
}

pub fn pending() -> Reply {
    state("pending", "")
}

/// The server gives the session in the body and in a cookie.
pub fn approved() -> Reply {
    let cookie = format!("session={SESSION}; Path=/; HttpOnly; Secure");
    let body = format!(r#"{{"success":true,"status":"redeemed","maybe_failure_type":null,"maybe_signed_session":"{SESSION}"}}"#);
    Reply::JsonWith(200, vec![("Set-Cookie", cookie)], body)
}

pub fn signed_in(name: &str) -> Reply {
    let body = serde_json::json!({
        "success": true,
        "logged_in": true,
        "user": { "user_token": "user_1", "username": name },
    });
    Reply::Json(200, body.to_string())
}
