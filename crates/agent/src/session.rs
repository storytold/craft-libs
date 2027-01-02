//! One conversation with a command-line agent: each turn runs the program once with the app's
//! tools served over MCP ([`crate::mcp_http`]), streams its answer to the panel, and resumes the
//! program's own conversation on the next turn.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::bridge::Remote;
use crate::tools::{AgentContext, Shown};
use crate::{CliKind, Connection, Image, Usage};

/// What the worker tells the panel while a request runs.
#[non_exhaustive]
pub enum ChatEvent {
    /// Streamed answer text.
    Text(String),
    /// Short live activity label while the agent is thinking or preparing tools (empty clears it).
    Status(String),
    /// A tool call started.
    ToolStart { id: String, name: String, args: Value },
    /// A tool call finished (`text` is a short summary for the card).
    ToolEnd { id: String, name: String, ok: bool, title: String, text: String },
    /// The agent wants to do something the app asks about first; `reply` takes the person's answer.
    Permission { id: String, name: String, args: Value, reason: String, reply: Sender<bool> },
    /// The call `id` stopped waiting for its answer (no answer in time): its card goes.
    PermissionExpired { id: String },
    /// Something a tool result shows the person whole ([`Shown`]).
    Shown(Shown),
    /// Tokens used so far in this conversation.
    Usage(Usage),
    /// The request failed (the program is missing, signed out, or reported an error).
    Error(String),
    /// The program's conversation could not be saved, so the chat may go on without all of it once it
    /// is opened again. `left`: it belongs to the chat that [`Worker::set_history`](crate::Worker::set_history)
    /// moved away from or whose unread conversation [`Worker::clear`](crate::Worker::clear) could not
    /// rename. Otherwise it belongs to the turn whose [`Done`](Self::Done) follows.
    Unsaved { error: String, left: bool },
    /// The program's conversation saved at `path` could not be read back, so the agent does not remember
    /// the chat that [`Worker::set_history`](crate::Worker::set_history) moved to. The file is kept.
    Unread { path: PathBuf, error: String },
    /// The request is over. `stopped`: the person pressed Stop.
    Done { stopped: bool },
}

/// A conversation with a command-line agent, bound to one window.
pub struct Agent {
    pub connection: Connection,
    context: Arc<dyn AgentContext>,
    remote: Remote,
    usage: Usage,
    /// 0: ask before what the app says needs an Allow, 1: auto. Shared with the panel's toggle, so
    /// changing it mid-request applies to the next tool call.
    pub permission: Arc<AtomicU8>,
    /// Whether a turn that changed the document ends with the agent looking at it once.
    pub review: Arc<AtomicBool>,
    /// The app's read-only mode, shared with the panel: a turn started while it is set gets the
    /// read-only tools, and any other call is refused while it is set or the turn started with it.
    pub read_only: Arc<AtomicBool>,
    /// The running turn started in the read-only mode (shared with the endpoint).
    turn_read_only: Arc<AtomicBool>,
    /// The running turn's Stop flag (shared with the endpoint, which ties each request to a turn).
    turn: crate::TurnFlag,
    /// The panel's event stream, for the tool calls the program makes over MCP (they arrive on the
    /// endpoint's threads, outside [`run_turn`](Self::run_turn)'s `out`).
    pub sink: Option<Arc<dyn Fn(ChatEvent) + Send + Sync>>,
    /// Where the program runs (beside the saved chats); a temporary folder without one.
    pub workdir: Option<PathBuf>,
    /// The program's conversation to resume, and which program it belongs to.
    cli_session: Option<(CliKind, String)>,
    /// Last known mode of the program's conversation. An interrupted switch can leave it unknown.
    cli_read_only: Option<bool>,
    /// The id of the panel's chat that the conversation belongs to, saved with it.
    pub(crate) chat: Option<u64>,
    /// The files whose conversation could not be read back: the next save there sets them aside first.
    unread: std::sync::Mutex<std::collections::HashSet<PathBuf>>,
    /// The app's tools served to the program, started on its first turn.
    #[cfg(not(target_arch = "wasm32"))]
    endpoint: Option<crate::mcp_http::Endpoint>,
    /// Set by the endpoint when the program changed the document this turn.
    edited: Arc<AtomicBool>,
    /// The skills `load_skill` answers from.
    pub skills: crate::skills::SkillBook,
}

impl Agent {
    pub fn new(connection: Connection, context: Arc<dyn AgentContext>, remote: Remote) -> Self {
        let skills = Arc::new(std::sync::RwLock::new(context.skills()));
        Self {
            connection,
            context,
            remote,
            usage: Usage::default(),
            permission: Arc::new(AtomicU8::new(0)),
            review: Arc::new(AtomicBool::new(true)),
            read_only: Arc::new(AtomicBool::new(false)),
            turn_read_only: Arc::new(AtomicBool::new(false)),
            turn: Arc::new(std::sync::RwLock::new(crate::Run::ended())),
            sink: None,
            workdir: None,
            cli_session: None,
            cli_read_only: None,
            chat: None,
            unread: std::sync::Mutex::default(),
            #[cfg(not(target_arch = "wasm32"))]
            endpoint: None,
            edited: Arc::new(AtomicBool::new(false)),
            skills,
        }
    }

    /// Switch the program or the model. A program's conversation lives in that program, so moving
    /// to another one starts a new conversation there.
    pub fn set_connection(&mut self, connection: Connection) {
        if self.cli_session.as_ref().is_some_and(|(kind, _)| *kind != connection.kind) {
            self.cli_session = None;
            self.cli_read_only = None;
        }
        self.connection = connection;
    }

    pub fn usage(&self) -> Usage {
        self.usage
    }

    /// Count the conversation's tokens on from `usage` (an app that also runs turns of its own).
    pub fn set_usage(&mut self, usage: Usage) {
        self.usage = usage;
    }

    /// The program's conversation the next turn resumes, for an app that saves it in a file of its
    /// own instead of [`save_history`](Self::save_history).
    pub fn resume(&self) -> Option<Resume> {
        self.cli_session.as_ref().map(|(kind, session)| Resume { kind: *kind, session: session.clone(), read_only: self.cli_read_only })
    }

    /// Resume `resume` on the next turn (`None`: a new conversation there).
    pub fn set_resume(&mut self, resume: Option<Resume>) {
        self.cli_read_only = resume.as_ref().and_then(|r| r.read_only);
        self.cli_session = resume.map(|r| (r.kind, r.session));
    }

    /// Forget the conversation (a new chat), keeping the connection.
    pub fn clear(&mut self) {
        self.usage = Usage::default();
        self.cli_session = None;
        self.cli_read_only = None;
    }

    /// Run one request to its end. `read_only`: the turn reads only, as decided when it was sent.
    /// Reports everything through `out` but the turn's end: `true` when the person stopped it, the
    /// error the one the panel shows as a failed turn. The caller sends [`ChatEvent::Done`] once it
    /// has saved what it keeps of the conversation, as the panel saves the transcript on it.
    pub fn run_turn(
        &mut self,
        text: &str,
        context: Option<String>,
        images: &[Image],
        read_only: bool,
        out: &dyn Fn(ChatEvent),
        cancel: &Arc<AtomicBool>,
    ) -> Result<bool, String> {
        let context = context.filter(|c| !c.trim().is_empty());
        self.turn_read_only.store(read_only, Ordering::Relaxed);
        let prompt = context.map_or_else(|| text.to_string(), |c| format!("{c}\n\n{text}"));
        let outcome = self.passes(&prompt, images, out, cancel);
        self.retire();
        outcome
    }

    /// End the run going on: a call of it still waiting for the window runs nothing, and the
    /// program's token no longer reaches the tools.
    fn retire(&self) {
        if let Ok(mut turn) = self.turn.write() {
            *turn = crate::Run::ended();
        }
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(endpoint) = &self.endpoint
            && let Err(e) = endpoint.renew()
        {
            log::warn!("{e}");
        }
    }

    /// The request and the optional look at its result; `true` when the person stopped it.
    fn passes(&mut self, prompt: &str, images: &[Image], out: &dyn Fn(ChatEvent), cancel: &Arc<AtomicBool>) -> Result<bool, String> {
        self.edited.store(false, Ordering::Relaxed);
        if self.pass(prompt, images, out, cancel)? {
            return Ok(true);
        }
        // What the request's run still has queued must not run during the look or the next run.
        self.retire();
        // One look at the result after a turn that changed it: the program gets the picture in the
        // same conversation and fixes what it sees.
        if self.review.load(Ordering::Relaxed)
            && self.edited.load(Ordering::Relaxed)
            && !cancel.load(Ordering::Relaxed)
            && let Some(review) = self.context.review()
            && !refused_now(&self.context, &self.read_only, &self.turn_read_only, &review)
            && let Some(image) = self.look(&review, out, cancel)
        {
            // The request itself is done; a program that can't take the picture leaves it at that.
            match self.pass(&review.prompt, &[image], out, cancel) {
                Ok(true) => return Ok(true),
                Ok(false) => {}
                Err(e) => out(ChatEvent::Text(format!("(The check of the result did not run: {})", crate::clip(&e, 200)))),
            }
        }
        Ok(false)
    }

    /// The request as the program gets it: the skills there are now (their names and descriptions;
    /// `load_skill` gives one whole), then the prompt. Codex skips the added instructions on
    /// resume, so each resumed request states the mode; other programs get a reminder when their
    /// last known mode differs.
    #[cfg(not(target_arch = "wasm32"))]
    fn request(&self, prompt: &str, resumed: bool) -> String {
        let mut text = match self.skills.read().ok().and_then(|s| crate::skills::catalog(&s)) {
            Some(catalog) => format!("{catalog}\n\n{prompt}"),
            None => prompt.to_string(),
        };
        let read_only = self.turn_read_only.load(Ordering::Relaxed);
        if let Some(set) = self.context.read_only()
            && resumed
            && (self.connection.kind == CliKind::Codex || self.cli_read_only != Some(read_only))
        {
            let note = if read_only { set.note } else { set.left_note };
            text = format!("{note}\n\n---\n\n{text}");
        }
        text
    }

    /// The app's instructions for this turn, with the read-only note while it reads only.
    #[cfg(not(target_arch = "wasm32"))]
    fn system(&self) -> String {
        let rules = self.context.instructions();
        match self.context.read_only() {
            Some(set) if self.turn_read_only.load(Ordering::Relaxed) => format!("{rules}\n\n---\n{}", set.note),
            _ => rules,
        }
    }

    /// Run the program once; `true` when the person stopped it.
    #[cfg(not(target_arch = "wasm32"))]
    fn pass(&mut self, prompt: &str, images: &[Image], out: &dyn Fn(ChatEvent), cancel: &Arc<AtomicBool>) -> Result<bool, String> {
        let kind = self.connection.kind;
        let program = crate::cli::locate(kind)
            .ok_or_else(|| format!("{} is not installed on this computer; install it or pick another agent", kind.label()))?;
        if self.endpoint.is_none() {
            let sink = self.sink.clone().ok_or_else(|| "the agent has no panel to report to".to_string())?;
            let gate = crate::mcp_http::Gate {
                context: self.context.clone(),
                permission: self.permission.clone(),
                sink,
                turn: self.turn.clone(),
                edited: self.edited.clone(),
                skills: self.skills.clone(),
                read_only: self.read_only.clone(),
                turn_read_only: self.turn_read_only.clone(),
            };
            let endpoint = crate::mcp_http::start(self.remote.clone(), gate).map_err(|e| format!("can't serve the app's tools: {e}"))?;
            self.endpoint = Some(endpoint);
        }
        let endpoint = self.endpoint.as_ref().ok_or_else(|| "can't serve the app's tools".to_string())?;
        // Each run gets a token and a stamp of its own: an earlier run, or what it left behind, is refused.
        let token = endpoint.renew()?;
        if let Ok(mut turn) = self.turn.write() {
            *turn = crate::Run::of(cancel);
        }
        let app = self.context.app_id().to_string();
        let workdir = self.workdir.clone().unwrap_or_else(|| std::env::temp_dir().join(format!("{}-agent", crate::cli::server_name(&app))));
        let session = self.cli_session.as_ref().filter(|(k, _)| *k == kind).map(|(_, s)| s.clone());
        let read_only = self.turn_read_only.load(Ordering::Relaxed);
        let system = self.system();
        let prompt = self.request(prompt, session.is_some());
        let turn = crate::cli::Turn {
            kind,
            program: &program,
            model: &self.connection.model,
            session: session.as_deref(),
            prompt: &prompt,
            system: &system,
            app: &app,
            app_name: self.context.app_name(),
            mcp_url: &endpoint.url,
            mcp_token: &token,
            workdir: &workdir,
            images,
        };
        let mut on_text = |t: &str| out(ChatEvent::Text(t.to_string()));
        let mut on_status = |s: &str| out(ChatEvent::Status(s.to_string()));
        let outcome = crate::cli::run_with_status(&turn, &mut on_text, &mut on_status, cancel);
        self.took(kind, read_only, outcome, out)
    }

    /// The web build starts no programs: every turn says so.
    #[cfg(target_arch = "wasm32")]
    fn pass(&mut self, _prompt: &str, _images: &[Image], _out: &dyn Fn(ChatEvent), _cancel: &Arc<AtomicBool>) -> Result<bool, String> {
        Err(crate::UNSUPPORTED.to_string())
    }

    /// Record the program's result and report whether the person stopped the turn.
    #[cfg(not(target_arch = "wasm32"))]
    fn took(&mut self, kind: CliKind, read_only: bool, outcome: crate::cli::Outcome, out: &dyn Fn(ChatEvent)) -> Result<bool, String> {
        if let Some(s) = outcome.session {
            self.cli_session = Some((kind, s));
        }
        if !outcome.stopped && outcome.error.is_none() {
            self.cli_read_only = Some(read_only);
        } else if self.cli_read_only != Some(read_only) {
            // The program may have received the new mode before the turn was interrupted.
            self.cli_read_only = None;
        }
        self.usage.input = self.usage.input.saturating_add(outcome.usage.input);
        self.usage.output = self.usage.output.saturating_add(outcome.usage.output);
        out(ChatEvent::Usage(self.usage));
        if outcome.stopped {
            return Ok(true);
        }
        match outcome.error {
            Some(e) => Err(e),
            None => Ok(false),
        }
    }

    /// Capture the result for a review, shown as a step in the panel; nothing once Stop was pressed.
    fn look(&self, review: &crate::tools::Review, out: &dyn Fn(ChatEvent), cancel: &Arc<AtomicBool>) -> Option<Image> {
        let id = "self-review".to_string();
        out(ChatEvent::ToolStart { id: id.clone(), name: review.tool.clone(), args: review.args.clone() });
        // The window gets to the capture later: Stop or the read-only mode may come first.
        let (stop, context, read_only, turn_read_only, held) =
            (cancel.clone(), self.context.clone(), self.read_only.clone(), self.turn_read_only.clone(), review.clone());
        let wanted = move || !stop.load(Ordering::Relaxed) && !refused_now(&context, &read_only, &turn_read_only, &held);
        let result = self.remote.call_while(&review.tool, &review.args, Arc::new(wanted));
        let image = result.first_image().filter(|_| !result.is_error);
        out(ChatEvent::ToolEnd {
            id,
            name: review.tool.clone(),
            ok: image.is_some(),
            title: "Checking the result".into(),
            text: if image.is_some() { "Looking at the result".into() } else { crate::clip(&result.joined_text(), 200) },
        });
        image
    }

    /// Save the conversation's state (the program's session to resume, the tokens used) to `path`. A file
    /// there that [`load_history`](Self::load_history), given the same path, could not read is first renamed to a free name
    /// beside it, such as `session.unread-1.json`; when that fails, nothing is written. A state over
    /// 64 MiB, which could not be read back, is an error too.
    pub fn save_history(&self, path: &Path) -> Result<(), String> {
        let bytes = serde_json::to_vec(&self.history()).map_err(|e| format!("can't encode the conversation: {e}"))?;
        crate::check_size(&bytes)?;
        let _saves = lock_saves();
        if self.left_unread(path) {
            crate::set_aside(path)?;
            self.set_unread(path, false);
        }
        crate::write_private(path, &bytes)
    }

    /// Whether the file at `path` could not be read back and is still there.
    pub(crate) fn left_unread(&self, path: &Path) -> bool {
        self.unread.lock().unwrap_or_else(std::sync::PoisonError::into_inner).contains(path)
    }

    /// Remember whether the file at `path` is one that was not read back, so a save there sets it aside.
    pub(crate) fn set_unread(&self, path: &Path, unread: bool) {
        let mut files = self.unread.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if unread {
            files.insert(path.to_path_buf());
        } else {
            files.remove(path);
        }
    }

    /// Whether there is nothing to save: no program's conversation and no tokens counted.
    pub(crate) fn is_empty(&self) -> bool {
        self.cli_session.is_none() && self.usage == Usage::default()
    }

    /// Whether the file at `path` already holds the conversation as it is now.
    pub(crate) fn is_saved_in(&self, path: &Path) -> bool {
        history_in(path).is_some_and(|file| file == self.history())
    }

    fn history(&self) -> HistoryFile {
        let (cli_kind, cli_session) = match &self.cli_session {
            Some((k, s)) => (Some(*k), Some(s.clone())),
            None => (None, None),
        };
        let cli_read_only = self.cli_session.as_ref().and(self.cli_read_only);
        HistoryFile { version: 1, usage: self.usage, cli_kind, cli_session, cli_read_only, chat: self.chat }
    }

    /// Read back a conversation saved by [`save_history`](Self::save_history). On macOS the file loses
    /// its access control list, unless its mode lets others use it or the list can't be removed. On an
    /// error the conversation stays as it was, and the next [`save_history`](Self::save_history) to
    /// `path` keeps the file under another name. A file over 64 MiB is an error.
    pub fn load_history(&mut self, path: &Path) -> Result<(), String> {
        self.load_history_of(path, None)
    }

    /// [`load_history`](Self::load_history), where a conversation of another chat than `chat` is an error too.
    pub(crate) fn load_history_of(&mut self, path: &Path, chat: Option<u64>) -> Result<(), String> {
        self.set_unread(path, true);
        let (saved, bytes) = crate::open_and_read(path).map_err(|e| format!("can't read the conversation: {}", crate::private_error(&e)))?;
        let file = parse_history(&bytes)?;
        if !file.is_of(chat) {
            return Err("the saved conversation belongs to another chat".to_string());
        }
        self.set_unread(path, false);
        crate::drop_access_list(path, &saved);
        self.chat = file.chat;
        self.usage = file.usage;
        self.cli_session = file.cli_kind.zip(file.cli_session);
        self.cli_read_only = file.cli_read_only;
        Ok(())
    }
}

/// A program's conversation to resume: which program, its session id, and whether its last turn
/// read only (`None`: unknown).
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Resume {
    pub kind: CliKind,
    pub session: String,
    pub read_only: Option<bool>,
}

impl Resume {
    pub fn new(kind: CliKind, session: impl Into<String>, read_only: Option<bool>) -> Self {
        Self { kind, session: session.into(), read_only }
    }
}

#[derive(PartialEq, Serialize, Deserialize)]
struct HistoryFile {
    version: u32,
    #[serde(default)]
    usage: Usage,
    /// The program's conversation id, resumed on the next turn.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    cli_kind: Option<CliKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    cli_session: Option<String>,
    /// Whether its last turn read only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    cli_read_only: Option<bool>,
    /// The id of the panel's chat it belongs to; none in a file of an earlier version.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    chat: Option<u64>,
}

impl HistoryFile {
    /// Whether it belongs to `chat`. A chat without an id takes any: an earlier version saved it.
    fn is_of(&self, chat: Option<u64>) -> bool {
        chat.is_none() || self.chat == chat
    }
}

/// Held while a conversation is saved, and while the panel gives a renamed one its name back. The rename that does so
/// can take two steps on a volume without a better one, and a conversation saved between them would be lost.
static SAVES: Mutex<()> = Mutex::new(());

/// Wait for the saves of other threads, and hold back theirs.
pub(crate) fn lock_saves() -> MutexGuard<'static, ()> {
    SAVES.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Whether a save has to wait now.
#[cfg(all(test, feature = "ui"))]
pub(crate) fn saves_are_held() -> bool {
    matches!(SAVES.try_lock(), Err(std::sync::TryLockError::WouldBlock))
}

/// Whether nothing at `path` has to be kept from `chat`: there is no file, or one that can be read back
/// as this chat's.
#[cfg(feature = "ui")]
pub(crate) fn belongs(path: &Path, chat: Option<u64>) -> bool {
    !crate::present(path) || history_in(path).is_some_and(|file| file.is_of(chat))
}

/// The saved conversation at `path`, if there is one this version reads.
fn history_in(path: &Path) -> Option<HistoryFile> {
    parse_history(&crate::read_file(path)?).ok()
}

/// The saved conversation in `bytes`. One that names a program without its conversation, or the other way
/// around, is damaged.
fn parse_history(bytes: &[u8]) -> Result<HistoryFile, String> {
    let file: HistoryFile = crate::parse_saved(bytes)?;
    if file.cli_kind.is_some() != file.cli_session.is_some() {
        return Err("the file is damaged (its conversation is incomplete)".to_string());
    }
    Ok(file)
}

/// Whether a chat opened with the file at `path` resumes a program's conversation.
pub(crate) fn resumes(path: &Path) -> bool {
    history_in(path).is_some_and(|file| file.cli_kind.is_some() && file.cli_session.is_some())
}

/// The first line of a tool's text, at most 160 characters, for its card.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn summarize(text: &str) -> String {
    let first = text.lines().find(|l| !l.trim().is_empty()).unwrap_or("").trim();
    let mut s: String = first.chars().take(160).collect();
    if first.chars().count() > 160 {
        s.push('…');
    }
    s
}

/// The arguments of a call waiting for an Allow, as one short line for its card.
pub fn approval_detail(args: &Value) -> String {
    let text = match args {
        Value::Object(m) if m.is_empty() => String::new(),
        Value::Null => String::new(),
        v => v.to_string(),
    };
    crate::clip(&text, 300)
}

/// Whether the read-only mode, as it is now, refuses the look at the result: the app's read-only
/// set decides it as it does for the program's own calls.
fn refused_now(context: &Arc<dyn AgentContext>, read_only: &AtomicBool, turn_read_only: &AtomicBool, review: &crate::tools::Review) -> bool {
    (read_only.load(Ordering::Relaxed) || turn_read_only.load(Ordering::Relaxed)) && context.read_only_refusal(&review.tool, &review.args).is_some()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ReadOnly;

    struct App;

    impl AgentContext for App {
        fn app_id(&self) -> &str {
            "sample"
        }
        fn app_name(&self) -> &str {
            "Sample"
        }
        fn instructions(&self) -> String {
            "rules".into()
        }
        fn approval(&self, _tool: &str, _args: &Value) -> Option<String> {
            None
        }
        fn read_only(&self) -> Option<ReadOnly> {
            Some(ReadOnly::new(["inspect"], "READ ONLY", "EDIT AGAIN"))
        }
    }

    fn agent(kind: CliKind) -> Agent {
        let (_bridge, remote) = crate::bridge::pair(Arc::new(|| {}));
        Agent::new(Connection::new(kind, ""), Arc::new(App), remote)
    }

    #[test]
    fn a_resumed_conversation_is_told_when_the_read_only_mode_changes() {
        let mut a = agent(CliKind::ClaudeCode);
        a.cli_session = Some((CliKind::ClaudeCode, "s".into()));
        a.cli_read_only = Some(false);
        a.turn_read_only.store(true, Ordering::Relaxed);
        assert!(a.request("hi", true).starts_with("READ ONLY"), "the mode changed since the last turn");
        a.cli_read_only = Some(true);
        assert_eq!(a.request("hi", true), "hi", "unchanged: nothing added");
        a.turn_read_only.store(false, Ordering::Relaxed);
        assert!(a.request("hi", true).starts_with("EDIT AGAIN"));
        assert_eq!(a.request("hi", false), "hi", "a new conversation gets the mode with its instructions");
        assert!(a.system().ends_with("rules"));
        a.turn_read_only.store(true, Ordering::Relaxed);
        assert!(a.system().contains("READ ONLY"));
    }

    /// A turn's mode changes, interrupted by Stop or a failure, and the chat reopened: each resumed
    /// request says the mode whenever the program may not know it (from FigCraft's Developer Mode).
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn an_interrupted_mode_change_is_said_again_until_a_turn_completes() {
        enum End {
            Ran,
            Stopped,
            Failed,
        }
        let dir = std::env::temp_dir().join(format!("craft-agent-mode-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("dir");
        let path = dir.join("chat.json");
        for kind in CliKind::ALL {
            let mut a = agent(kind);
            let mut turn = |read_only: bool, note: Option<&str>, end: End| {
                a.turn_read_only.store(read_only, Ordering::Relaxed);
                let request = a.request("next", a.cli_session.is_some());
                match note {
                    Some(note) => assert!(request.starts_with(note) && request.ends_with("next"), "{kind:?}: {request}"),
                    None => assert_eq!(request, "next", "{kind:?}"),
                }
                let outcome = crate::cli::Outcome {
                    session: Some("s-1".into()),
                    usage: Usage::default(),
                    stopped: matches!(end, End::Stopped),
                    error: matches!(end, End::Failed).then(|| "could not start".to_string()),
                };
                let _ = a.took(kind, read_only, outcome, &|_| {});
            };
            let codex = |note| (kind == CliKind::Codex).then_some(note);
            turn(false, None, End::Ran);
            // The program got the read-only note and started answering before Stop; then straight back.
            turn(true, Some("READ ONLY"), End::Stopped);
            turn(false, Some("EDIT AGAIN"), End::Ran);
            turn(false, codex("EDIT AGAIN"), End::Ran);
            // Into the mode again, until a turn completes.
            turn(true, Some("READ ONLY"), End::Stopped);
            turn(true, Some("READ ONLY"), End::Failed);
            turn(true, Some("READ ONLY"), End::Ran);
            turn(true, codex("READ ONLY"), End::Ran);
            // Stopped on the way out, then the chat is reopened in the mode: the mode is unknown.
            turn(false, Some("EDIT AGAIN"), End::Stopped);
            a.save_history(&path).expect("saved");
            let mut back = agent(kind);
            back.load_history(&path).expect("loaded");
            back.turn_read_only.store(true, Ordering::Relaxed);
            assert!(back.request("next", back.cli_session.is_some()).starts_with("READ ONLY"), "{kind:?} resumed in the mode");
            assert_eq!(back.request("first", false), "first", "a new conversation gets the mode with its instructions");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn every_request_names_the_skills_there_are_now() {
        let a = agent(CliKind::ClaudeCode);
        assert_eq!(a.request("hi", false), "hi", "no skills: nothing added");
        if let Ok(mut book) = a.skills.write() {
            book.push(crate::Skill::builtin("Landing page", "A marketing page", "- Hero first"));
        }
        for resumed in [false, true] {
            let text = a.request("hi", resumed);
            assert!(text.contains("Landing page: A marketing page") && text.ends_with("hi"), "{text}");
            assert!(!text.contains("Hero first"), "the body waits for load_skill: {text}");
        }
    }

    #[test]
    fn codex_is_told_the_mode_on_every_resumed_turn() {
        let mut a = agent(CliKind::Codex);
        a.cli_read_only = Some(false);
        assert!(a.request("hi", true).starts_with("EDIT AGAIN"), "Codex skips the instructions on resume");
    }

    #[test]
    fn another_program_starts_a_new_conversation_and_the_state_round_trips() {
        let mut a = agent(CliKind::ClaudeCode);
        a.cli_session = Some((CliKind::ClaudeCode, "s-1".into()));
        a.cli_read_only = Some(true);
        a.usage = Usage { input: 5, output: 2 };
        let dir = std::env::temp_dir().join(format!("craft-agent-history-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("dir");
        let path = dir.join("chat.json");
        a.save_history(&path).expect("saved");
        let mut b = agent(CliKind::ClaudeCode);
        #[cfg(target_os = "macos")]
        {
            crate::tests::share_file(&path);
            let flag = |flag: &str| std::process::Command::new("/usr/bin/chflags").arg(flag).arg(&path).status().expect("chflags").success();
            assert!(flag("uchg"));
            let locked = b.load_history(&path);
            assert!(flag("nouchg"));
            locked.expect("a file that keeps its list is read back too");
            assert!(craft_owner_only::has_access_list(&path).expect("access control list"));
        }
        b.load_history(&path).expect("read back");
        #[cfg(target_os = "macos")]
        crate::tests::assert_private(&path);
        assert_eq!(b.cli_session, a.cli_session);
        assert_eq!(b.cli_read_only, Some(true));
        assert_eq!(b.usage(), a.usage());
        b.set_connection(Connection::new(CliKind::Codex, ""));
        assert_eq!(b.cli_session, None, "Codex can't resume Claude Code's conversation");
        for text in ["{", r#"{"version":9}"#] {
            std::fs::write(&path, text).expect("write");
            #[cfg(target_os = "macos")]
            crate::tests::share_file(&path);
            assert!(b.load_history(&path).is_err());
            #[cfg(target_os = "macos")]
            assert!(craft_owner_only::has_access_list(&path).expect("access control list"));
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_failed_save_is_an_error_only_when_a_conversation_is_lost() {
        let dir = std::env::temp_dir().join(format!("craft-agent-lost-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("dir");
        // A folder path that is a file: nothing can be written in it.
        let blocked = dir.join("blocked");
        std::fs::write(&blocked, b"").expect("file");
        let path = blocked.join("session.json");
        let mut a = agent(CliKind::ClaudeCode);
        assert_eq!(crate::save(&a, Some(&path)), Ok(()), "no conversation yet");
        a.cli_session = Some((CliKind::ClaudeCode, "s-1".into()));
        assert!(crate::save(&a, Some(&path)).is_err());
        assert_eq!(crate::save(&a, None), Ok(()), "a chat in memory");

        let path = dir.join("session.json");
        a.save_history(&path).expect("saved");
        assert!(a.is_saved_in(&path));
        a.usage.input += 1;
        assert!(!a.is_saved_in(&path), "the conversation went on");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn the_worker_says_which_chats_conversation_was_not_saved() {
        let dir = std::env::temp_dir().join(format!("craft-agent-worker-unsaved-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("session.json");
        let mut a = agent(CliKind::ClaudeCode);
        a.cli_session = Some((CliKind::ClaudeCode, "s-1".into()));
        a.save_history(&path).expect("saved");
        let (_bridge, remote) = crate::bridge::pair(Arc::new(|| {}));
        let worker = crate::Worker::spawn(Connection::new(CliKind::ClaudeCode, ""), Arc::new(App), remote, Arc::new(|| {}));
        // Stopped before it begins, so no program starts, whether one is installed or not.
        let turn = || {
            let cancel = Arc::new(AtomicBool::new(true));
            let turn = crate::Command::Turn { text: "hi".into(), context: None, images: Vec::new(), read_only: false, cancel };
            assert!(worker.commands.send(turn).is_ok());
        };
        // `Some(left)` for each save that failed and `None` for the end of a turn, up to the next `ends`.
        let seen = |ends: usize| {
            let mut seen = Vec::new();
            while seen.iter().filter(|e: &&Option<bool>| e.is_none()).count() < ends {
                match worker.events.recv().expect("the worker runs") {
                    ChatEvent::Unsaved { left, .. } => seen.push(Some(left)),
                    ChatEvent::Done { .. } => seen.push(None),
                    _ => {}
                }
            }
            seen
        };
        worker.set_history(Some(path.clone())).expect("sent");
        turn();
        assert_eq!(seen(1), [None], "saved: nothing to say");
        // A folder with something in it in the file's place: it can be neither replaced nor removed.
        std::fs::remove_file(&path).expect("the saved conversation");
        std::fs::create_dir_all(path.join("full")).expect("dir");
        turn();
        worker.set_history(None).expect("sent");
        // Its end shows that the move is over.
        turn();
        assert_eq!(seen(2), [Some(false), None, Some(true), None], "the turn's before its end, then the left chat's");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_conversation_that_cant_be_read_is_renamed_by_the_next_save() {
        let dir = craft_testkit::temp::TempDir::new("agent-unread-history").expect("dir");
        let path = dir.path().join("session.json");
        let read = |name: &str| std::fs::read(dir.path().join(name)).ok();
        let mut a = agent(CliKind::ClaudeCode);
        a.cli_session = Some((CliKind::ClaudeCode, "s-2".into()));
        for (n, text) in [(1, &b"{"[..]), (2, br#"{"version":9}"#), (3, br#"{"version":1,"cli_kind":"claudeCode"}"#)] {
            std::fs::write(&path, text).expect("write");
            assert!(a.load_history(&path).is_err());
            assert!(a.left_unread(&path));
            a.save_history(&path).expect("saved");
            a.save_history(&path).expect("saved again");
            assert_eq!(read(&format!("session.unread-{n}.json")).as_deref(), Some(text));
        }
        assert_eq!(read("session.unread-4.json"), None, "only the files that could not be read are kept");
        assert!(a.is_saved_in(&path));

        // Another file read in between changes nothing about it.
        let other = dir.path().join("other.json");
        a.save_history(&other).expect("saved");
        std::fs::write(&path, b"{").expect("write");
        assert!(a.load_history(&path).is_err());
        a.load_history(&other).expect("read back");
        a.save_history(&path).expect("saved");
        assert_eq!(read("session.unread-4.json").as_deref(), Some(&b"{"[..]));

        // A folder in the file's place can't be renamed: nothing is written or removed.
        std::fs::remove_file(&path).expect("remove");
        std::fs::create_dir(&path).expect("dir");
        assert!(a.load_history(&path).is_err());
        assert!(crate::save(&a, Some(&path)).is_err());
        a.clear();
        assert!(crate::save(&a, Some(&path)).is_err(), "it may be resumed once it can be read");
        assert!(path.is_dir());
    }

    #[test]
    fn a_conversation_too_large_to_be_read_back_is_not_saved() {
        let dir = craft_testkit::temp::TempDir::new("agent-large-history").expect("dir");
        let path = dir.path().join("session.json");
        let mut a = agent(CliKind::ClaudeCode);
        a.save_history(&path).expect("saved");
        a.cli_session = Some((CliKind::ClaudeCode, "s".repeat(crate::MAX_READ_FILE_BYTES as usize)));
        assert!(a.save_history(&path).is_err());
        a.load_history(&path).expect("the earlier file is still there");
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn the_worker_says_which_conversation_it_cant_read_and_keeps_its_file() {
        let dir = craft_testkit::temp::TempDir::new("agent-worker-unread").expect("dir");
        let path = dir.path().join("session.json");
        std::fs::write(&path, b"{").expect("write");
        let (_bridge, remote) = crate::bridge::pair(Arc::new(|| {}));
        let worker = crate::Worker::spawn(Connection::new(CliKind::ClaudeCode, ""), Arc::new(App), remote, Arc::new(|| {}));
        // Stopped before it begins, so no program starts. What was reported up to its end.
        let turn = || {
            let cancel = Arc::new(AtomicBool::new(true));
            let turn = crate::Command::Turn { text: "hi".into(), context: None, images: Vec::new(), read_only: false, cancel };
            assert!(worker.commands.send(turn).is_ok());
            let mut unread = Vec::new();
            loop {
                match worker.events.recv().expect("the worker runs") {
                    ChatEvent::Unread { path, .. } => unread.push(path),
                    ChatEvent::Unsaved { error, .. } => panic!("{error}"),
                    ChatEvent::Done { .. } => return unread,
                    _ => {}
                }
            }
        };
        worker.set_history(Some(path.clone())).expect("sent");
        worker.set_history(None).expect("sent");
        assert_eq!(turn(), std::slice::from_ref(&path));
        assert_eq!(std::fs::read(&path).expect("kept"), b"{", "nothing came after it");
        worker.set_history(Some(path.clone())).expect("sent");
        assert_eq!(turn(), std::slice::from_ref(&path));
        assert_eq!(std::fs::read(dir.path().join("session.unread-1.json")).expect("renamed"), b"{");
        assert!(history_in(&path).is_some(), "the new conversation is saved in its place");
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn the_worker_says_when_clearing_cant_rename_an_unread_conversation() {
        let dir = craft_testkit::temp::TempDir::new("agent-worker-clear-unread").expect("dir");
        let path = dir.path().join("session.json");
        std::fs::create_dir_all(path.join("full")).expect("dir");
        let (_bridge, remote) = crate::bridge::pair(Arc::new(|| {}));
        let worker = crate::Worker::spawn(Connection::new(CliKind::ClaudeCode, ""), Arc::new(App), remote, Arc::new(|| {}));
        worker.set_history(Some(path.clone())).expect("sent");
        worker.clear().expect("sent");
        // End the worker after the clear so a missing event fails the test instead of waiting.
        worker.commands.send(crate::Command::Shutdown).expect("sent");
        assert!(matches!(worker.events.recv().expect("unread"), ChatEvent::Unread { path: unread, .. } if unread == path));
        assert!(matches!(worker.events.recv().expect("unsaved"), ChatEvent::Unsaved { left: true, .. }));
        assert!(path.join("full").is_dir(), "the unread directory stays");
    }

    #[cfg(unix)]
    #[test]
    fn an_unchanged_conversation_stays_when_its_folder_cant_be_written() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = std::env::temp_dir().join(format!("craft-agent-unchanged-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("session.json");
        let mut a = agent(CliKind::ClaudeCode);
        a.cli_session = Some((CliKind::ClaudeCode, "s-1".into()));
        a.save_history(&path).expect("saved");
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o500)).expect("mode");
        let can_write = std::fs::write(dir.join("probe"), b"").is_ok();
        let saved = crate::save(&a, Some(&path));
        let unchanged = a.is_saved_in(&path);
        a.cli_session = None;
        let cleared = crate::save(&a, Some(&path));
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).expect("mode");
        assert_eq!(saved, Ok(()));
        assert!(unchanged);
        assert!(can_write || cleared.is_err(), "the older session would resume");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_turn_that_ended_leaves_no_live_stamp_behind() {
        // No panel to report to (and maybe no program): the turn fails, which is one of its ends.
        let mut a = agent(CliKind::ClaudeCode);
        let cancel = Arc::new(AtomicBool::new(false));
        if let Ok(mut t) = a.turn.write() {
            *t = crate::Run::of(&cancel);
        }
        assert!(a.run_turn("hi", None, &[], false, &|_| {}, &cancel).is_err());
        let now = a.turn.read().map(|t| t.clone()).ok();
        assert!(now.is_some_and(|t| t.stopped()), "a call of the ended turn could still run");
    }

    #[test]
    fn a_card_summary_is_the_first_line_and_short() {
        assert_eq!(summarize("\n  first line \nsecond"), "first line");
        assert!(summarize(&"é".repeat(400)).chars().count() <= 161);
    }
}
