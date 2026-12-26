//! The connection to a plugin process: newline-delimited JSON-RPC 2.0 over its standard input
//! and output. Reading and writing happen on their own threads, so a plugin that stops reading
//! or never answers costs a timeout, never a hung app. Standard error goes to the log.

use std::path::Path;
use std::time::Duration;

use serde_json::Value as Json;

use crate::manifest::RunSpec;

/// What starting an add-in needs.
#[derive(Clone, Copy, Debug)]
pub struct Launch<'a> {
    /// The add-in's id (its threads and log lines are named after it).
    pub id: &'a str,
    /// The manifest's `run`. A `command` with a path separator is relative to `dir`.
    pub run: &'a RunSpec,
    /// The add-in's folder: the process runs in it and gets it as `CRAFT_PLUGIN_DIR`.
    pub dir: &'a Path,
    /// The app's id, sent as `CRAFT_HOST`.
    pub host_id: &'a str,
    /// More environment variables (an app's own names for its folder and version).
    pub env: &'a [(&'a str, &'a str)],
}

/// A failed request. `fatal`: the connection can't be trusted any more (the process exited, a
/// timeout left an answer in flight, the stream broke) and is restarted.
#[derive(Debug)]
pub struct RequestError {
    pub message: String,
    pub fatal: bool,
}

/// The host's answer to a plugin's request (protocol 1.1): `Ok(result)` or an error.
pub type HostHandler<'a> = dyn FnMut(&str, &Json) -> Result<Json, HostError> + 'a;

/// A JSON-RPC error the host answers a plugin's request with.
#[derive(Debug)]
pub struct HostError {
    pub code: i64,
    pub message: String,
    pub data: Json,
}

impl HostError {
    /// The plugin asked for a method the host doesn't have.
    pub fn unknown() -> HostError {
        HostError { code: -32601, message: "the host has no such method".into(), data: Json::Null }
    }
}

impl RequestError {
    fn fatal(message: impl Into<String>) -> RequestError {
        RequestError { message: message.into(), fatal: true }
    }
}

/// Sends lines to a running plugin without waiting for anything (protocol 2: notifications and
/// answers to the plugin's own requests, interleaved with the app's requests).
#[derive(Clone)]
pub struct Notifier(std::sync::mpsc::SyncSender<Vec<u8>>);

/// Messages waiting for an add-in to read them. One that stops reading costs the sender an
/// error once this many wait, never the app's memory.
pub const MAX_OUTBOX: usize = 1_024;

impl Notifier {
    /// Sends one JSON-RPC message. Never waits: an error when the add-in has exited, or has
    /// the maximum number of queued messages it has not yet read.
    pub fn send(&self, msg: &Json) -> Result<(), String> {
        let mut bytes = serde_json::to_vec(msg).map_err(|e| format!("encoding a message: {e}"))?;
        bytes.push(b'\n');
        self.send_line(bytes)
    }

    fn send_line(&self, bytes: Vec<u8>) -> Result<(), String> {
        use std::sync::mpsc::TrySendError;
        self.0.try_send(bytes).map_err(|e| match e {
            TrySendError::Full(_) => format!("the plugin isn't reading: {MAX_OUTBOX} messages wait for it"),
            TrySendError::Disconnected(_) => "the plugin stopped reading".to_string(),
        })
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub use native::Connection;

#[cfg(target_arch = "wasm32")]
pub use web::Connection;

#[cfg(target_arch = "wasm32")]
mod web {
    use super::{Duration, HostHandler, Json, Launch, Notifier, RequestError};

    /// The browser can't start processes: plugins need the desktop app or the CLI.
    pub struct Connection;

    impl Connection {
        pub fn start(_launch: &Launch<'_>) -> Result<Connection, String> {
            Err("plugins need the desktop app or the CLI".into())
        }
        pub fn request(&mut self, _method: &str, _params: Json, _timeout: Duration) -> Result<Json, RequestError> {
            Err(RequestError::fatal("plugins need the desktop app or the CLI"))
        }
        pub fn request_with(&mut self, _method: &str, _params: Json, _timeout: Duration, _host: &mut HostHandler<'_>) -> Result<Json, RequestError> {
            Err(RequestError::fatal("plugins need the desktop app or the CLI"))
        }
        pub fn request_bounded(
            &mut self,
            _method: &str,
            _params: Json,
            _timeout: Duration,
            _hard: bool,
            _host: &mut HostHandler<'_>,
        ) -> Result<Json, RequestError> {
            Err(RequestError::fatal("plugins need the desktop app or the CLI"))
        }
        pub fn notify(&self, _method: &str, _params: Json) -> Result<(), String> {
            Err("plugins need the desktop app or the CLI".into())
        }
        pub fn sender(&self) -> Option<Notifier> {
            None
        }
        pub fn shutdown(self) {}
    }
}

#[cfg(not(target_arch = "wasm32"))]
mod native {
    use std::io::{BufRead, BufReader, Read, Write};
    use std::process::{Child, Command, Stdio};
    use std::sync::mpsc::{Receiver, RecvTimeoutError, TrySendError, sync_channel};
    use std::time::Instant;

    use serde_json::json;

    use crate::push::{self, FloodMeter, Incoming};

    use super::{Duration, HostError, HostHandler, Json, Launch, MAX_OUTBOX, Notifier, RequestError};

    /// Messages of a request in progress that the app hasn't taken yet. An add-in that sends
    /// more without being asked is cut off.
    const MAX_INBOX: usize = 1_024;
    /// How long a failed request waits for the add-in's last words on standard error.
    const LAST_WORDS: Duration = Duration::from_millis(500);
    /// Longest line read from a plugin (a large array result fits).
    const MAX_LINE: u64 = 64 << 20;
    const MAX_STDERR_LINE: u64 = 64 << 10;

    /// What the reader and a request that ends agree on, under one lock.
    #[derive(Default)]
    struct Routing {
        /// A request of the app's is waiting for its answer: the plugin's own requests go to it
        /// (protocol 1.1 `host/…`), not to the push queue.
        in_request: bool,
        /// Counts everything that goes to the push queue, whichever side puts it there.
        meter: FloodMeter,
        flooded: bool,
    }

    impl Routing {
        /// Counts one message for the push queue. False once the plugin floods: the app is told
        /// once, and nothing more of this plugin's is pushed.
        fn admit(&mut self, id: &str, now_secs: u64) -> bool {
            if self.flooded {
                return false;
            }
            if self.meter.hit(now_secs) {
                log::warn!("plugin {id}: more than {} messages a second: stopped", push::FLOOD_RATE);
                self.cut_off(id);
                return false;
            }
            true
        }

        /// The plugin flooded the app, by either limit: nothing more of it is pushed, and the
        /// app is told once.
        fn cut_off(&mut self, id: &str) {
            if !self.flooded {
                self.flooded = true;
                push::push(id, Incoming::Flood);
            }
        }
    }

    /// The time a request has. One rule for everything the request receives, the add-in's
    /// answer and its own calls alike: what is taken at or after the deadline is late.
    struct Deadline {
        at: Instant,
        timeout: Duration,
        hard: bool,
    }

    impl Deadline {
        fn new(now: Instant, timeout: Duration, hard: bool) -> Deadline {
            Deadline { at: now + timeout, timeout, hard }
        }

        /// The time left at `now`; `None` once it is up, the deadline itself included.
        fn left(&self, now: Instant) -> Option<Duration> {
            let left = self.at.saturating_duration_since(now);
            (!left.is_zero()).then_some(left)
        }

        /// The host has answered a call of the add-in's at `now`: a soft deadline starts again,
        /// a hard one stays where it was.
        fn answered(&mut self, now: Instant) {
            if !self.hard {
                self.at = now + self.timeout;
            }
        }
    }

    pub struct Connection {
        id: String,
        /// The plugin's last lines of standard error, for the message when it exits.
        stderr_tail: std::sync::Arc<std::sync::Mutex<Vec<String>>>,
        /// Disconnects when standard error has been read to its end.
        stderr_done: Receiver<()>,
        child: Child,
        to_plugin: Notifier,
        from_plugin: Receiver<Result<Json, String>>,
        next_id: u64,
        /// The reader holds this lock while it routes a message and the request while it ends,
        /// so no message is routed to a request that has just finished.
        routing: std::sync::Arc<std::sync::Mutex<Routing>>,
        /// When the plugin started: the clock its messages are counted against.
        started: Instant,
        /// Why the add-in is gone, when the reader said so between two requests.
        gone: Option<String>,
    }

    impl Connection {
        pub fn start(launch: &Launch<'_>) -> Result<Connection, String> {
            let Launch { id, run, dir, host_id, env } = *launch;
            // Absolute, so the program's path means the same before and after the child changes
            // into the folder.
            let dir = &std::path::absolute(dir).map_err(|e| format!("can't find the add-in's folder {}: {e}", dir.display()))?;
            let program = if run.command.contains('/') || run.command.contains('\\') { dir.join(&run.command) } else { run.command.clone().into() };
            // Keep normal runtime paths but do not pass the host process's arbitrary environment.
            let runtime_env = ["PATH", "HOME", "USERPROFILE", "SystemRoot", "WINDIR", "TMP", "TEMP", "TMPDIR"];
            let runtime_env = runtime_env.into_iter().filter_map(|key| std::env::var_os(key).map(|value| (key, value)));
            let mut child = Command::new(&program)
                .args(&run.args)
                .current_dir(dir)
                .env_clear()
                .envs(runtime_env)
                .envs(env.iter().map(|(k, v)| (k, v)))
                .env("CRAFT_PLUGIN_DIR", dir)
                .env("CRAFT_HOST", host_id)
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .map_err(|e| format!("can't start {}: {e}", program.display()))?;
            let (Some(stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
                let _ = child.kill();
                let _ = child.wait();
                return Err("the plugin's standard input and output are not available".into());
            };
            let id = id.to_string();

            let (to_plugin, outbox) = sync_channel::<Vec<u8>>(MAX_OUTBOX);
            let to_plugin = Notifier(to_plugin);
            let writer = std::thread::Builder::new().name(format!("plugin-{id}-in")).spawn(move || {
                let mut stdin = stdin;
                while let Ok(bytes) = outbox.recv() {
                    if stdin.write_all(&bytes).and_then(|_| stdin.flush()).is_err() {
                        break;
                    }
                }
            });

            let (inbox, from_plugin) = sync_channel::<Result<Json, String>>(MAX_INBOX);
            let rid = id.clone();
            let routing: std::sync::Arc<std::sync::Mutex<Routing>> = Default::default();
            let busy = routing.clone();
            let started = Instant::now();
            // Protocol 2: standard output is read all the time. Answers to the app's requests go
            // to the request waiting for them; what the plugin says on its own goes to the push
            // queue the app's main loop takes from.
            let reader = std::thread::Builder::new().name(format!("plugin-{id}-out")).spawn(move || {
                let mut out = BufReader::new(stdout);
                let mut line = Vec::new();
                loop {
                    line.clear();
                    match out.by_ref().take(MAX_LINE).read_until(b'\n', &mut line) {
                        Ok(0) => {
                            push::push(&rid, Incoming::Exited("the plugin exited".into()));
                            let _ = inbox.try_send(Err("the plugin exited".into()));
                            break;
                        }
                        Ok(_) if !line.ends_with(b"\n") && line.len() as u64 >= MAX_LINE => {
                            push::push(&rid, Incoming::Exited("the plugin sent a message larger than 64 MiB".into()));
                            let _ = inbox.try_send(Err("the plugin sent a message larger than 64 MiB".into()));
                            break;
                        }
                        Ok(_) => match serde_json::from_slice::<Json>(&line) {
                            Ok(msg) => {
                                let method = msg.get("method").and_then(Json::as_str);
                                // `host/…` requests during one of the app's requests are still
                                // answered by that request (protocol 1.1).
                                // Held until the message is routed: a request that ends meanwhile
                                // waits, then hands on what it didn't take.
                                let mut routing = crate::lock(&busy);
                                let in_request = routing.in_request;
                                let pushed = method.is_some_and(|m| m.starts_with("collab/") || !in_request);
                                if pushed {
                                    if routing.flooded {
                                        continue;
                                    }
                                    if line.len() > push::MAX_PUSH_LINE {
                                        log::warn!("plugin {rid}: dropped a message of {} bytes", line.len());
                                        push::push(&rid, Incoming::Overlong);
                                        continue;
                                    }
                                    if !routing.admit(&rid, started.elapsed().as_secs()) {
                                        continue;
                                    }
                                    push::push(&rid, Incoming::Message(msg));
                                } else if !in_request {
                                    // No method and no request waiting: an answer nobody asked for.
                                    log::debug!("plugin {rid}: ignored an answer to no request");
                                } else {
                                    match inbox.try_send(Ok(msg)) {
                                        Ok(()) => {}
                                        Err(TrySendError::Full(_)) => {
                                            log::warn!("plugin {rid}: more than {MAX_INBOX} messages during one request: stopped");
                                            // What already waits for the request isn't handed
                                            // on to the push queue when the request ends.
                                            routing.cut_off(&rid);
                                            break;
                                        }
                                        Err(TrySendError::Disconnected(_)) => break,
                                    }
                                }
                            }
                            Err(_) => {
                                let text = String::from_utf8_lossy(&line);
                                if !text.trim().is_empty() {
                                    let shown: String = text.trim().chars().take(300).collect();
                                    log::warn!("plugin {rid}: ignored a line that is not JSON: {shown}");
                                }
                            }
                        },
                        Err(e) => {
                            push::push(&rid, Incoming::Exited(format!("reading from the plugin: {e}")));
                            let _ = inbox.try_send(Err(format!("reading from the plugin: {e}")));
                            break;
                        }
                    }
                }
            });

            let stderr_tail: std::sync::Arc<std::sync::Mutex<Vec<String>>> = Default::default();
            let (stderr_open, stderr_done) = sync_channel::<()>(0);
            if let Some(stderr) = child.stderr.take() {
                let eid = id.clone();
                let tail = stderr_tail.clone();
                let _ = std::thread::Builder::new().name(format!("plugin-{id}-err")).spawn(move || {
                    // Dropped when this thread ends: that is how the connection knows.
                    let _open = stderr_open;
                    let mut err = BufReader::new(stderr);
                    let mut line = Vec::new();
                    loop {
                        line.clear();
                        match err.by_ref().take(MAX_STDERR_LINE).read_until(b'\n', &mut line) {
                            Ok(0) | Err(_) => break,
                            Ok(_) => {
                                let text = String::from_utf8_lossy(&line).trim_end().to_string();
                                log::info!("plugin {eid}: {text}");
                                let mut t = match tail.lock() {
                                    Ok(g) => g,
                                    Err(p) => p.into_inner(),
                                };
                                if t.len() >= 3 {
                                    t.remove(0);
                                }
                                t.push(text.chars().take(300).collect());
                            }
                        }
                    }
                });
            }

            if writer.is_err() || reader.is_err() {
                let _ = child.kill();
                let _ = child.wait();
                return Err("can't start the plugin's I/O threads".into());
            }
            Ok(Connection { id, stderr_tail, stderr_done, child, to_plugin, from_plugin, next_id: 1, routing, started, gone: None })
        }

        pub fn request(&mut self, method: &str, params: Json, timeout: Duration) -> Result<Json, RequestError> {
            self.request_with(method, params, timeout, &mut |_, _| Err(HostError::unknown()))
        }

        /// [`Connection::request`], answering the plugin's own requests (protocol 1.1: `host/…`)
        /// with `host` while it works. Each answer starts the timeout again: a macro that keeps
        /// calling the host is working, not hung.
        pub fn request_with(&mut self, method: &str, params: Json, timeout: Duration, host: &mut HostHandler<'_>) -> Result<Json, RequestError> {
            self.request_bounded(method, params, timeout, false, host)
        }

        /// [`Connection::request_with`]; `hard`: `timeout` is the whole time the request has,
        /// however often the plugin calls the host meanwhile (events, protocol 1.2).
        ///
        /// Nothing the add-in sends is taken once the time is up: neither its answer nor a call
        /// of its own, even one that arrived just before.
        ///
        /// `host` runs on this thread and can't be interrupted, so the request lasts at least
        /// as long as `host` takes: `host` has to return within the time that is left. When it
        /// overruns a hard deadline, the add-in still gets the answer to its call, and the
        /// request then fails as late however soon the add-in's own answer follows.
        pub fn request_bounded(
            &mut self,
            method: &str,
            params: Json,
            timeout: Duration,
            hard: bool,
            host: &mut HostHandler<'_>,
        ) -> Result<Json, RequestError> {
            if let Some(why) = &self.gone {
                return Err(RequestError::fatal(why.clone()));
            }
            crate::lock(&self.routing).in_request = true;
            let r = self.request_inner(method, params, timeout, hard, host);
            self.end_request();
            r
        }

        /// Ends the request and hands on what the add-in sent for it that it didn't take: its
        /// own requests and notifications go to the push queue, where the app answers them,
        /// counted against the flood limit like the ones the reader puts there; late answers are
        /// dropped.
        fn end_request(&mut self) {
            let shared = self.routing.clone();
            let mut routing = crate::lock(&shared);
            routing.in_request = false;
            let now = self.started.elapsed().as_secs();
            while let Ok(left) = self.from_plugin.try_recv() {
                match left {
                    Ok(msg) if msg.get("method").is_some() => {
                        if routing.admit(&self.id, now) {
                            push::push(&self.id, Incoming::Message(msg));
                        }
                    }
                    Ok(_) => log::debug!("plugin {}: ignored a late answer", self.id),
                    Err(why) => self.gone = Some(why),
                }
            }
        }

        /// Sends a notification (no answer expected), interleaved with requests.
        pub fn notify(&self, method: &str, params: Json) -> Result<(), String> {
            self.to_plugin.send(&json!({"jsonrpc": "2.0", "method": method, "params": params}))
        }

        /// A handle that sends to this plugin from anywhere, without the connection.
        pub fn sender(&self) -> Option<Notifier> {
            Some(self.to_plugin.clone())
        }

        fn request_inner(
            &mut self,
            method: &str,
            params: Json,
            timeout: Duration,
            hard: bool,
            host: &mut HostHandler<'_>,
        ) -> Result<Json, RequestError> {
            let id = self.next_id;
            self.next_id = self.next_id.wrapping_add(1);
            let mut bytes = serde_json::to_vec(&json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}))
                .map_err(|e| RequestError::fatal(format!("encoding the request: {e}")))?;
            bytes.push(b'\n');
            self.to_plugin.send_line(bytes).map_err(RequestError::fatal)?;
            let late = || RequestError::fatal(format!("{method} took longer than {} ms", timeout.as_millis()));
            let mut deadline = Deadline::new(Instant::now(), timeout, hard);
            loop {
                // Messages already waiting are received even with no time left, so the deadline
                // is checked here and not left to the receive.
                let Some(left) = deadline.left(Instant::now()) else {
                    return Err(late());
                };
                let msg = match self.from_plugin.recv_timeout(left) {
                    Ok(Ok(msg)) => msg,
                    Ok(Err(e)) => return Err(RequestError::fatal(self.with_stderr(e))),
                    Err(RecvTimeoutError::Timeout) => return Err(late()),
                    Err(RecvTimeoutError::Disconnected) => return Err(RequestError::fatal(self.with_stderr("the plugin exited".into()))),
                };
                // Not once the time is up, even for a message that was received just before:
                // the add-in's answer is as late then as a call of its own.
                if deadline.left(Instant::now()).is_none() {
                    return Err(late());
                }
                if let Some(call) = msg.get("method").and_then(Json::as_str) {
                    // The plugin asks the host something while it works (or notifies it).
                    let answer = host(call, msg.get("params").unwrap_or(&Json::Null));
                    if msg.get("id").is_none() {
                        // A notification this request's host doesn't take is one for the app,
                        // as it would be between two requests.
                        if answer.is_err_and(|e| e.code == HostError::unknown().code) {
                            let now = self.started.elapsed().as_secs();
                            if crate::lock(&self.routing).admit(&self.id, now) {
                                push::push(&self.id, Incoming::Message(msg));
                            }
                        }
                    } else if let Some(rid) = msg.get("id") {
                        let reply = match answer {
                            Ok(result) => json!({"jsonrpc": "2.0", "id": rid, "result": result}),
                            Err(e) => json!({"jsonrpc": "2.0", "id": rid, "error": {"code": e.code, "message": e.message, "data": e.data}}),
                        };
                        let mut bytes = serde_json::to_vec(&reply).map_err(|e| RequestError::fatal(format!("encoding an answer: {e}")))?;
                        bytes.push(b'\n');
                        self.to_plugin.send_line(bytes).map_err(RequestError::fatal)?;
                    }
                    deadline.answered(Instant::now());
                    continue;
                }
                if msg.get("id").and_then(Json::as_u64) != Some(id) {
                    log::debug!("plugin {}: ignored message {msg}", self.id);
                    continue;
                }
                if let Some(err) = msg.get("error") {
                    let text = err.get("message").and_then(Json::as_str).map(str::to_string).unwrap_or_else(|| err.to_string());
                    return Err(RequestError { message: text, fatal: false });
                }
                return Ok(msg.get("result").cloned().unwrap_or(Json::Null));
            }
        }

        /// `message`, then what the plugin last wrote to standard error (why it exited, say).
        fn with_stderr(&self, message: String) -> String {
            // Wait for the error reader to have the process's last words: until standard error
            // ends, but not for long (a process the add-in started may hold it open).
            let _ = self.stderr_done.recv_timeout(LAST_WORDS);
            let tail = match self.stderr_tail.lock() {
                Ok(g) => g.join(" / "),
                Err(p) => p.into_inner().join(" / "),
            };
            if tail.is_empty() { message } else { format!("{message}: {tail}") }
        }

        /// Asks the plugin to exit, then makes sure it has.
        pub fn shutdown(mut self) {
            let _ = self.to_plugin.send_line(b"{\"jsonrpc\":\"2.0\",\"method\":\"shutdown\"}\n".to_vec());
            let deadline = Instant::now() + Duration::from_millis(500);
            while Instant::now() < deadline {
                if matches!(self.child.try_wait(), Ok(Some(_))) {
                    return;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
        }
    }

    impl Drop for Connection {
        fn drop(&mut self) {
            if matches!(self.child.try_wait(), Ok(None)) {
                let _ = self.child.kill();
            }
            let _ = self.child.wait();
        }
    }

    #[cfg(test)]
    mod tests {
        use super::{Deadline, Duration, Incoming, Instant, Routing, push};

        #[test]
        fn the_deadline_itself_is_late_and_only_a_soft_one_starts_again() {
            let start = Instant::now();
            let second = Duration::from_secs(1);
            let tick = Duration::from_nanos(1);
            for hard in [false, true] {
                let deadline = Deadline::new(start, second, hard);
                assert_eq!(deadline.left(start), Some(second));
                assert_eq!(deadline.left(start + second - tick), Some(tick), "the last moment is in time");
                assert_eq!(deadline.left(start + second), None, "the deadline itself is not");
                assert_eq!(deadline.left(start + second + tick), None);
            }
            // The host answers a call half a second in.
            let half = Duration::from_millis(500);
            let mut soft = Deadline::new(start, second, false);
            soft.answered(start + half);
            assert_eq!(soft.left(start + second), Some(half), "a working add-in gets the whole timeout again");
            let mut hard = Deadline::new(start, second, true);
            hard.answered(start + half);
            assert_eq!(hard.left(start + second), None, "the whole time is the whole time");
        }

        #[test]
        fn a_flood_is_said_once_and_ends_what_is_pushed() {
            let id = "unit.routing.flood";
            let mut routing = Routing::default();
            let mut admitted = 0u32;
            // Twice the rate each second, for longer than the limit allows.
            for second in 0..u64::from(push::FLOOD_SECONDS) + 2 {
                for _ in 0..push::FLOOD_RATE * 2 {
                    admitted += u32::from(routing.admit(id, second));
                }
            }
            assert!(admitted < push::FLOOD_RATE * 2 * push::FLOOD_SECONDS, "the flood was cut off");
            assert!(!routing.admit(id, 1_000), "and a quiet spell doesn't bring the plugin back");
            assert_eq!(push::take_for(id).iter().filter(|p| p.incoming == Incoming::Flood).count(), 1);
        }

        #[test]
        fn a_plugin_cut_off_for_one_limit_is_cut_off_for_the_other() {
            let id = "unit.routing.cutoff";
            let mut routing = Routing::default();
            assert!(routing.admit(id, 0));
            // The reader does this when a request's messages overflow.
            routing.cut_off(id);
            routing.cut_off(id);
            assert!(!routing.admit(id, 0), "what the request left isn't handed on");
            assert_eq!(push::take_for(id).iter().filter(|p| p.incoming == Incoming::Flood).count(), 1);
        }
    }
}
