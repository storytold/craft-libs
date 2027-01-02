//! The in-app agent window every Craft app can show.
//!
//! The person's own command-line agent (Claude Code, Codex or OpenCode, signed in with their own
//! plan) runs a turn at a time against the app's tools: the app implements [`AgentTools`] (its tool
//! list and calls, on the UI thread, each confined to the agent folders it passes) and
//! [`AgentContext`] (its names, instructions and approval rules). The panel owns a [`Worker`] (the
//! agent thread); its tool calls reach the UI thread through the [`bridge`], and the program reaches
//! them over a loopback MCP endpoint (`mcp_http`) that only it holds the token for.
//!
//! With `ui`, `panel` is the chat panel. On the web (`wasm32`) the crate builds and every turn
//! answers [`UNSUPPORTED`]: a browser page starts no programs.
//!
//! First copied from FigCraft's in-app agent (storytold/figcraft `crates/agent`, `crates/ui-egui/src/chat.rs`).

#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

pub mod bridge;
#[cfg(not(target_arch = "wasm32"))]
pub mod cli;
#[cfg(not(target_arch = "wasm32"))]
pub mod mcp_http;
#[cfg(feature = "ui")]
pub mod panel;
pub mod session;
pub mod skills;
pub mod tools;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};

pub use craft_mcp::roots::Roots;
pub use session::{Agent, ChatEvent, Resume, approval_detail};
pub use skills::{Skill, SkillBook};
pub use tools::{AgentContext, AgentTools, ReadOnly, Review, Shown, ToolResult, Wanted};

/// What a turn answers where no program can be started (the web build).
pub const UNSUPPORTED: &str = "command-line agents run only in the desktop app: a web page can't start Claude Code, Codex or OpenCode";

/// Token counts a conversation used.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Usage {
    pub input: u64,
    pub output: u64,
}

/// One image travelling with a request: base64 data and its media type.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Image {
    pub mime: String,
    pub data: String,
}

/// Which installed command-line agent a conversation runs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum CliKind {
    /// The person's own Claude Code install (`claude`), signed in with their Claude plan.
    #[default]
    ClaudeCode,
    /// The person's own Codex install (`codex`), signed in with their ChatGPT plan.
    Codex,
    /// The person's own OpenCode install (`opencode`), with the providers it is signed in to.
    OpenCode,
}

impl CliKind {
    /// Every kind, in the order the panel offers them.
    pub const ALL: [CliKind; 3] = [CliKind::ClaudeCode, CliKind::Codex, CliKind::OpenCode];

    /// The program's name, as people know it (a product name, not translated).
    pub fn label(self) -> &'static str {
        match self {
            CliKind::ClaudeCode => "Claude Code",
            CliKind::Codex => "Codex",
            CliKind::OpenCode => "OpenCode",
        }
    }

    /// The program a turn runs.
    pub fn program(self) -> &'static str {
        match self {
            CliKind::ClaudeCode => "claude",
            CliKind::Codex => "codex",
            CliKind::OpenCode => "opencode",
        }
    }

    /// How to install it: on Windows when `windows`, else on macOS or Linux.
    pub fn install_command(self, windows: bool) -> &'static str {
        match self {
            CliKind::ClaudeCode if windows => r#"powershell -ExecutionPolicy ByPass -c "irm https://claude.ai/install.ps1 | iex""#,
            CliKind::ClaudeCode => "curl -fsSL https://claude.ai/install.sh | bash",
            CliKind::Codex if windows => r#"powershell -ExecutionPolicy ByPass -c "irm https://chatgpt.com/codex/install.ps1 | iex""#,
            CliKind::Codex => "brew install codex",
            // npm's launcher (`opencode.cmd`) is one the agent can run.
            CliKind::OpenCode if windows => "npm install -g opencode-ai",
            CliKind::OpenCode => "curl -fsSL https://opencode.ai/install | bash",
        }
    }

    /// How to sign in, when it is installed but signed out.
    pub fn login_command(self) -> &'static str {
        match self {
            CliKind::ClaudeCode => "claude auth login",
            CliKind::Codex => "codex login",
            CliKind::OpenCode => "opencode auth login",
        }
    }

    /// Models offered before the program is asked for its own list (empty: its default only).
    pub fn models(self) -> &'static [&'static str] {
        match self {
            CliKind::ClaudeCode => &["sonnet", "opus", "haiku"],
            CliKind::Codex | CliKind::OpenCode => &[],
        }
    }
}

/// The program a conversation runs, the model it asks for (empty: the program's default), and the
/// reasoning or thinking effort it asks for (`None`: the program's default).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct Connection {
    pub kind: CliKind,
    #[serde(default)]
    pub model: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning: Option<String>,
}

impl Connection {
    pub fn new(kind: CliKind, model: impl Into<String>) -> Self {
        Self { kind, model: model.into(), reasoning: None }
    }

    /// Ask the program for a reasoning or thinking effort level; empty or whitespace-only keeps the
    /// program's default.
    pub fn with_reasoning(mut self, level: impl Into<String>) -> Self {
        let level = level.into();
        let trimmed = level.trim();
        self.reasoning = (!trimmed.is_empty()).then(|| trimmed.to_string());
        self
    }
}

/// How much the agent does without asking.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Permission {
    /// Changes to the open document run at once; what the app's
    /// [`approval`](AgentContext::approval) names waits for the person's Allow.
    #[default]
    Ask,
    /// Everything runs at once, still inside the agent folders.
    Auto,
}

/// Whether a command-line agent can be used.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Status {
    /// Not found on this computer.
    Missing,
    /// Installed but not signed in.
    SignedOut(PathBuf),
    /// Installed and signed in (or the program could not tell; the first turn will).
    Ready(PathBuf),
    /// No program can run here (the web build).
    Unsupported,
}

/// Whether `kind` is installed and signed in. Runs it briefly, so call it off the UI thread.
pub fn status(kind: CliKind) -> Status {
    #[cfg(not(target_arch = "wasm32"))]
    {
        cli::status(kind)
    }
    #[cfg(target_arch = "wasm32")]
    {
        let _ = kind;
        Status::Unsupported
    }
}

/// The models `kind` offers: the program's own list where it gives one (OpenCode), else
/// [`CliKind::models`]. Runs it briefly, so call it off the UI thread.
pub fn models(kind: CliKind) -> Vec<String> {
    #[cfg(not(target_arch = "wasm32"))]
    if let Some(listed) = cli::models(kind) {
        return listed;
    }
    kind.models().iter().map(|m| (*m).to_string()).collect()
}

/// Cut a text to at most `max` bytes, keeping both ends: the start names what ran and the end holds
/// the error or the summary.
pub fn clip(text: &str, max: usize) -> String {
    if text.len() <= max {
        return text.to_string();
    }
    // The marker counts against `max`; its number has at most as many digits as the text's length.
    let marker = "\n…[ bytes left out]…\n".len() + text.len().to_string().len();
    if max <= marker {
        let mut end = max;
        while end > 0 && !text.is_char_boundary(end) {
            end -= 1;
        }
        return text[..end].to_string();
    }
    let keep = (max - marker) / 2;
    let mut start = keep;
    while start > 0 && !text.is_char_boundary(start) {
        start -= 1;
    }
    let mut end = text.len() - keep;
    while end < text.len() && !text.is_char_boundary(end) {
        end += 1;
    }
    format!("{}\n…[{} bytes left out]…\n{}", &text[..start], end - start, &text[end..])
}

/// Create `path`, which must not exist yet, holding `bytes` and readable only by the person: mode
/// `0600` on Unix and no access control list on macOS, and on Windows an access list of the person
/// and SYSTEM only from the moment the file exists. An existing `path` is an error of kind [`std::io::ErrorKind::AlreadyExists`] and is
/// left as it is; a file that was created but could not be written is removed again.
pub(crate) fn create_private(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    #[cfg(windows)]
    {
        // Unsynced, as on Unix: the chat panel saves on the thread that draws the window.
        craft_platform::owner_only::create_private_file_unsynced(path, bytes)
    }
    #[cfg(not(windows))]
    {
        use std::io::Write as _;
        #[cfg(target_os = "macos")]
        let mut file = craft_owner_only::open_new_file_without_list(path)?;
        #[cfg(not(target_os = "macos"))]
        let mut file = {
            let mut opts = std::fs::OpenOptions::new();
            opts.write(true).create_new(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt as _;
                opts.mode(0o600);
            }
            opts.open(path)?
        };
        let written = file.write_all(bytes).and_then(|()| file.flush());
        drop(file);
        if written.is_err() {
            let _ = std::fs::remove_file(path);
        }
        written
    }
}

/// What went wrong with a private file, for a message: the kind of a system error, and the whole
/// text of any other error, such as the one for a volume that keeps no access lists.
pub(crate) fn private_error(e: &std::io::Error) -> String {
    if e.kind() == std::io::ErrorKind::Other { e.to_string() } else { e.kind().to_string() }
}

/// Write `bytes` to `path` through a temporary file beside it, readable only by the person (mode
/// `0600` on Unix, without an access control list on macOS; on Windows an access list of the person
/// and SYSTEM only, which replaces the one an earlier file at `path` had). It fails on a Windows volume that keeps no access lists.
/// The temporary file is always a new one: a file someone else left at that name is never written.
pub fn write_private(path: &Path, bytes: &[u8]) -> Result<(), String> {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("can't make the folder: {}", e.kind()))?;
    }
    for _ in 0..16 {
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        // Without the file's own name, so a name of the greatest length a file can have still works.
        let tmp = path.with_file_name(format!(".craft-agent.{}-{n}.tmp", std::process::id()));
        match create_private(&tmp, bytes) {
            Ok(()) => {
                let renamed = std::fs::rename(&tmp, path);
                if renamed.is_err() {
                    let _ = std::fs::remove_file(&tmp);
                }
                return renamed.map_err(|e| format!("can't replace the file: {}", e.kind()));
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(format!("can't write the file: {}", private_error(&e))),
        }
    }
    Err("can't write the file: no free temporary name".to_string())
}

/// The greatest size of a chat's file that is read back.
pub(crate) const MAX_READ_FILE_BYTES: u64 = 64 * 1024 * 1024;

/// The open file at `path` and its bytes, for [`drop_access_list`] once the bytes are known to be the
/// person's chat. Anything but a regular file of at most [`MAX_READ_FILE_BYTES`] is an error, and the
/// size is checked before the file is read.
pub(crate) fn open_and_read(path: &Path) -> std::io::Result<(std::fs::File, Vec<u8>)> {
    use std::io::Read as _;
    // Before it is opened: opening a named pipe waits for its other end.
    if !std::fs::metadata(path)?.is_file() {
        return Err(std::io::Error::other("not a regular file"));
    }
    let mut file = std::fs::File::open(path)?;
    let mut bytes = Vec::new();
    if file.metadata()?.len() <= MAX_READ_FILE_BYTES {
        // One byte more than the limit, to notice a file that grows while it is read.
        file.by_ref().take(MAX_READ_FILE_BYTES + 1).read_to_end(&mut bytes)?;
        if bytes.len() as u64 <= MAX_READ_FILE_BYTES {
            return Ok((file, bytes));
        }
    }
    Err(std::io::ErrorKind::FileTooLarge.into())
}

/// An error for a chat's file of `bytes` that [`open_and_read`] would not read back.
pub(crate) fn check_size(bytes: &[u8]) -> Result<(), String> {
    if bytes.len() as u64 > MAX_READ_FILE_BYTES { Err("the chat is too large".to_string()) } else { Ok(()) }
}

/// The bytes of the file at `path`, as [`open_and_read`] reads it; an error counts as none.
pub(crate) fn read_file(path: &Path) -> Option<Vec<u8>> {
    open_and_read(path).ok().map(|(_, bytes)| bytes)
}

/// The chat's file in `bytes`, when it has version 1. The version is read first, as a file of another
/// version may have another form.
pub(crate) fn parse_saved<T: serde::de::DeserializeOwned>(bytes: &[u8]) -> Result<T, String> {
    #[derive(Deserialize)]
    struct Version {
        version: u32,
    }
    // The place only: the error's own text can quote the chat.
    let damaged = |e: serde_json::Error| format!("the file is damaged (line {}, column {})", e.line(), e.column());
    if serde_json::from_slice::<Version>(bytes).map_err(damaged)?.version != 1 {
        return Err("the file was saved by another version".to_string());
    }
    serde_json::from_slice(bytes).map_err(damaged)
}

/// Rename the file at `path`, which could not be read back, to a free name beside it
/// (`transcript.unread-1.json`), so a new file can be written at `path`. The new name is returned, or
/// none when there is no file; on an error the file stays where it is.
pub(crate) fn set_aside(path: &Path) -> Result<Option<PathBuf>, String> {
    let failed = |e: std::io::Error| format!("can't keep the file that could not be read: {}", private_error(&e));
    // A link is renamed itself, whether its target can be reached or not.
    match std::fs::symlink_metadata(path) {
        Ok(meta) if meta.is_file() || meta.is_symlink() => {}
        Ok(_) => return Err(failed(std::io::Error::other("not a regular file"))),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(failed(e)),
    }
    // At most this much of each part, so the longer name is still one that a file can have.
    let part = |s: Option<&std::ffi::OsStr>, max: usize| s.map(|s| s.to_string_lossy().chars().take(max).collect::<String>());
    let stem = part(path.file_stem(), 40).unwrap_or_default();
    let extension = part(path.extension(), 10).map(|s| format!(".{s}")).unwrap_or_default();
    for n in 1..=1000 {
        let aside = path.with_file_name(format!("{stem}.unread-{n}{extension}"));
        // An empty file takes the name first: a rename alone would replace a file already kept there.
        match create_private(&aside, b"") {
            Ok(()) => {
                let renamed = std::fs::rename(path, &aside);
                if renamed.is_err() {
                    let _ = std::fs::remove_file(&aside);
                }
                return renamed.map(|()| Some(aside)).map_err(failed);
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(failed(e)),
        }
    }
    Err("can't keep the file that could not be read: no free name".to_string())
}

/// Remove the access control list that an earlier version could leave on the private `file`, opened at
/// `path`, on macOS. When that fails, the log has a warning and the file stays in use.
pub(crate) fn drop_access_list(path: &Path, file: &std::fs::File) {
    #[cfg(target_os = "macos")]
    if let Err(e) = craft_owner_only::remove_access_list_if_private(path, file) {
        log::warn!("the access control list of the saved chat can't be removed ({})", e.kind());
    }
    #[cfg(not(target_os = "macos"))]
    let _ = (path, file);
}

/// One run of the program: a tool call belongs to the run it arrived in, and acts only while that
/// run is the current one and its turn was not stopped. A turn's request and its look at the result
/// are two runs sharing one Stop flag.
pub struct Run {
    stop: Arc<AtomicBool>,
}

impl Run {
    /// A run of the turn whose Stop flag is `stop`.
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn of(stop: &Arc<AtomicBool>) -> Arc<Self> {
        Arc::new(Self { stop: stop.clone() })
    }

    /// The stand-in between runs: nothing belongs to it.
    pub(crate) fn ended() -> Arc<Self> {
        Arc::new(Self { stop: Arc::new(AtomicBool::new(true)) })
    }

    /// Whether the person stopped its turn (always, for the stand-in between runs).
    pub fn stopped(&self) -> bool {
        self.stop.load(Ordering::Relaxed)
    }
}

/// The run going on now.
pub type TurnFlag = Arc<std::sync::RwLock<Arc<Run>>>;

/// The id under which a resumed chat goes on, set once: by the worker when it reads the conversation, or by
/// the panel when the person leaves the chat before that. Both use what is set, so their files agree.
pub(crate) type ResumedAs = Arc<std::sync::OnceLock<Option<u64>>>;

/// How the worker starts on the file of a chat it moves to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Start {
    /// Go on with the conversation in the file, if it exists. A file of another chat than `chat` counts as
    /// one that can't be read. When it can't be read, the new conversation is the one of the chat `otherwise`,
    /// unless `resumed_as` is set already.
    Resume { chat: Option<u64>, otherwise: Option<u64>, resumed_as: ResumedAs },
    /// The chat is empty: start a new conversation and clear the file, unless it can't be read.
    #[cfg(feature = "ui")]
    Empty { chat: Option<u64> },
    /// The chat could not be read: start a new conversation, and keep the file, which belongs to that
    /// chat, until a turn or a new chat sets it aside.
    #[cfg(feature = "ui")]
    KeepFile { chat: Option<u64> },
}

/// What the panel tells the worker to do.
enum Command {
    Turn {
        text: String,
        context: Option<String>,
        /// Images the person attached.
        images: Vec<Image>,
        /// The turn reads only, as decided when it was sent.
        read_only: bool,
        /// This turn's own Stop flag.
        cancel: Arc<AtomicBool>,
    },
    /// Switch the program or the model; another program starts a new conversation.
    SetConnection(Connection),
    /// Move the conversation to another file (the next document's chat): the current one is saved
    /// first, then the new one is opened as the [`Start`] says.
    SetHistory(Option<PathBuf>, Start),
    /// Forget the conversation; the next one is of this chat.
    Clear(Option<u64>),
    Shutdown,
}

/// The agent thread the panel talks to. It lives as long as the conversation does.
pub struct Worker {
    commands: Sender<Command>,
    /// Events of the running (or last) turn, drained by the panel every frame.
    pub events: Receiver<ChatEvent>,
    /// The Stop flags of the turns sent and not yet ended (a turn drops its flag when it ends). Each
    /// turn gets its own, so Stop reaches the running turn and those still queued behind it, and a
    /// new turn never undoes the Stop of one still ending.
    cancel: Mutex<Vec<std::sync::Weak<AtomicBool>>>,
    /// 0: ask first ([`Permission::Ask`]), 1: auto.
    pub permission: Arc<AtomicU8>,
    /// Whether a turn that changes the document ends with a look at it.
    pub review: Arc<AtomicBool>,
    /// The app's read-only mode: the next turn gets the read-only tool set, and a call to anything
    /// else is refused while it is set.
    pub read_only: Arc<AtomicBool>,
    /// The skills the agent can load; the panel keeps it current.
    pub skills: SkillBook,
    /// False once the thread ended (a panic included), so the panel can say so.
    alive: Arc<AtomicBool>,
    handle: Option<std::thread::JoinHandle<()>>,
}

/// Clears the worker's `alive` flag however the thread ends, a panic included.
struct Alive(Arc<AtomicBool>);

impl Drop for Alive {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Relaxed);
    }
}

const STOPPED: &str = "the agent thread stopped";

impl Worker {
    /// Start an agent thread for `connection`, whose tool calls go through `remote` to the window.
    /// `wake` asks the window for a frame (each event comes between frames).
    pub fn spawn(connection: Connection, context: Arc<dyn AgentContext>, remote: bridge::Remote, wake: Arc<dyn Fn() + Send + Sync>) -> Self {
        let (commands, inbox) = channel::<Command>();
        let (out, events) = channel::<ChatEvent>();
        let mut agent = Agent::new(connection, context.clone(), remote);
        let cancel = Mutex::new(Vec::new());
        let (permission, review, read_only, skills) = (agent.permission.clone(), agent.review.clone(), agent.read_only.clone(), agent.skills.clone());
        let alive = Arc::new(AtomicBool::new(true));
        // A web page starts no threads (nor programs): the worker answers every turn itself.
        if cfg!(target_arch = "wasm32") {
            return Self { commands, events, cancel, permission, review, read_only, skills, alive, handle: None };
        }
        let thread_alive = alive.clone();
        let name = format!("{}-agent", context.app_id());
        let spawned = std::thread::Builder::new().name(name).spawn(move || {
            let _alive = Alive(thread_alive);
            let mut history: Option<PathBuf> = None;
            // Every event wakes the window: it is idle between frames and would otherwise show
            // the answer only on the next pointer move.
            let shared: Arc<dyn Fn(ChatEvent) + Send + Sync> = Arc::new(move |event: ChatEvent| {
                let _ = out.send(event);
                wake();
            });
            agent.sink = Some(shared.clone());
            let sink = |event: ChatEvent| shared(event);
            while let Ok(command) = inbox.recv() {
                match command {
                    Command::Turn { text, context, images, read_only, cancel } => {
                        let stopped = agent.run_turn(&text, context, &images, read_only, &sink, &cancel).unwrap_or_else(|e| {
                            sink(ChatEvent::Error(e));
                            false
                        });
                        // The program's conversation is saved before the panel saves the transcript on
                        // `Done`: a reopened chat pairs this turn with an older conversation only when
                        // `Unsaved` said so.
                        if let Err(error) = save(&agent, history.as_deref()) {
                            sink(ChatEvent::Unsaved { error, left: false });
                        }
                        sink(ChatEvent::Done { stopped });
                    }
                    Command::Clear(chat) => {
                        agent.clear();
                        agent.chat = chat;
                        // Report an unread conversation that could not be renamed. Other failures
                        // are only logged because the panel resumes none for a chat it reads back empty.
                        if let Some(path) = history.as_deref()
                            && let Err(error) = save(&agent, Some(path))
                            && agent.left_unread(path)
                        {
                            sink(ChatEvent::Unsaved { error, left: true });
                        }
                    }
                    Command::SetConnection(c) => agent.set_connection(c),
                    Command::SetHistory(path, start) => {
                        // A file that could not be read stays as it is when nothing came after it.
                        let untouched = history.as_deref().is_some_and(|p| agent.left_unread(p)) && agent.is_empty();
                        if !untouched && let Err(error) = save(&agent, history.as_deref()) {
                            sink(ChatEvent::Unsaved { error, left: true });
                        }
                        history = path;
                        // The next conversation starts empty unless its own file holds one.
                        agent.clear();
                        // The program runs beside the saved chats, never in a project; without a folder
                        // it runs in the temporary one, not in the last document's.
                        agent.workdir = history.as_deref().and_then(Path::parent).map(|dir| dir.join("cli"));
                        match (history.as_deref(), start) {
                            (None, _) => {}
                            (Some(path), Start::Resume { chat, otherwise, resumed_as }) => {
                                agent.chat = chat;
                                let read = if present(path) { agent.load_history_of(path, chat) } else { Ok(()) };
                                let id = *resumed_as.get_or_init(|| if read.is_ok() { chat } else { otherwise });
                                // A chat without an id keeps the one in the file.
                                if read.is_err() || id != chat {
                                    agent.chat = id;
                                }
                                if let Err(error) = read {
                                    log::warn!("{error}");
                                    sink(ChatEvent::Unread { path: path.to_path_buf(), error });
                                }
                            }
                            #[cfg(feature = "ui")]
                            (Some(path), Start::Empty { chat }) => {
                                // Read only to keep a file that can't be.
                                if present(path) {
                                    let _ = agent.load_history(path);
                                    agent.clear();
                                }
                                agent.chat = chat;
                                // Opening a chat never renames a file: a turn or a new chat does. Only
                                // logged when it fails.
                                if !agent.left_unread(path) {
                                    let _ = save(&agent, Some(path));
                                }
                            }
                            #[cfg(feature = "ui")]
                            (Some(path), Start::KeepFile { chat }) => {
                                agent.chat = chat;
                                agent.set_unread(path, true);
                            }
                        }
                    }
                    Command::Shutdown => break,
                }
            }
        });
        let handle = match spawned {
            Ok(h) => Some(h),
            Err(e) => {
                log::warn!("can't start the agent thread: {e}");
                alive.store(false, Ordering::Relaxed);
                None
            }
        };
        Self { commands, events, cancel, permission, review, read_only, skills, alive, handle }
    }

    /// Send a request: `text` as the person typed it, `context` (the app's document summary) before
    /// it, `images` attached; `read_only` holds for the whole turn. On the web it answers
    /// [`UNSUPPORTED`].
    pub fn send_turn(&self, text: String, context: Option<String>, images: Vec<Image>, read_only: bool) -> Result<(), String> {
        if cfg!(target_arch = "wasm32") {
            return Err(UNSUPPORTED.to_string());
        }
        let cancel = Arc::new(AtomicBool::new(false));
        match self.cancel.lock() {
            Ok(mut flags) => {
                flags.retain(|f| f.strong_count() > 0);
                flags.push(Arc::downgrade(&cancel));
            }
            Err(_) => return Err(STOPPED.to_string()),
        }
        self.commands.send(Command::Turn { text, context, images, read_only, cancel }).map_err(|_| STOPPED.to_string())
    }

    /// Forget the conversation (a new chat).
    pub fn clear(&self) -> Result<(), String> {
        self.commands.send(Command::Clear(None)).map_err(|_| STOPPED.to_string())
    }

    /// [`clear`](Self::clear), with `chat` as the id of the new chat.
    #[cfg(feature = "ui")]
    pub(crate) fn clear_for(&self, chat: Option<u64>) -> Result<(), String> {
        self.commands.send(Command::Clear(chat)).map_err(|_| STOPPED.to_string())
    }

    pub fn set_connection(&self, connection: Connection) -> Result<(), String> {
        self.commands.send(Command::SetConnection(connection)).map_err(|_| STOPPED.to_string())
    }

    /// Move the conversation to another file (the next document's chat). When the current one can't be
    /// saved first, [`ChatEvent::Unsaved`] says so. When the conversation in the next file can't be read
    /// back, [`ChatEvent::Unread`] says so and a new one starts; the file is renamed, not replaced, once
    /// there is something to save.
    pub fn set_history(&self, path: Option<PathBuf>) -> Result<(), String> {
        self.start_history(path, Start::Resume { chat: None, otherwise: None, resumed_as: ResumedAs::default() })
    }

    /// [`set_history`](Self::set_history), opening the next file as `start` says.
    pub(crate) fn start_history(&self, path: Option<PathBuf>, start: Start) -> Result<(), String> {
        self.commands.send(Command::SetHistory(path, start)).map_err(|_| STOPPED.to_string())
    }

    /// Ask the running turn, and those sent after it, to stop: the program is ended; the changes
    /// it already made stay.
    pub fn stop(&self) {
        if let Ok(flags) = self.cancel.lock() {
            for flag in flags.iter().filter_map(std::sync::Weak::upgrade) {
                flag.store(true, Ordering::Relaxed);
            }
        }
    }

    pub fn set_permission(&self, permission: Permission) {
        self.permission.store(u8::from(permission == Permission::Auto), Ordering::Relaxed);
    }

    pub fn set_review(&self, on: bool) {
        self.review.store(on, Ordering::Relaxed);
    }

    /// The app's read-only mode on or off.
    pub fn set_read_only(&self, on: bool) {
        self.read_only.store(on, Ordering::Relaxed);
    }

    /// False once the agent thread ended (a panic included).
    pub fn alive(&self) -> bool {
        self.alive.load(Ordering::Relaxed)
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.stop();
        let _ = self.commands.send(Command::Shutdown);
        // The thread may be waiting on the program; it ends after that. Dropping the handle
        // detaches it rather than blocking the UI thread here.
        self.handle.take();
    }
}

/// Save the program's conversation to `path`, when the chat has one. The error is for a chat that would
/// go on without all of its conversation once it is opened again.
fn save(agent: &Agent, path: Option<&Path>) -> Result<(), String> {
    let Some(path) = path else { return Ok(()) };
    let Err(error) = agent.save_history(path) else { return Ok(()) };
    log::warn!("{error}");
    // An unchanged conversation in a place that can't be written now is still there to resume.
    if agent.is_saved_in(path) {
        return Ok(());
    }
    // A file that could not be read is never removed, and the chat may resume it once it can be.
    if agent.left_unread(path) {
        return Err(error);
    }
    // The file left would resume an older conversation than the transcript shows: without it,
    // the chat goes on in a new one.
    if let Err(e) = std::fs::remove_file(path)
        && e.kind() != std::io::ErrorKind::NotFound
    {
        log::warn!("can't remove the outdated conversation: {}", e.kind());
    }
    // No conversation yet, and no older one that would be resumed in its place.
    if agent.resume().is_none() && !session::resumes(path) {
        return Ok(());
    }
    Err(error)
}

/// Whether something is saved at `path`. A missing file is the normal first-chat case; any other
/// failure to look counts as present, and so does a link whose target is missing, so that reading it
/// names the error.
pub(crate) fn present(path: &Path) -> bool {
    !std::fs::symlink_metadata(path).is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn connection_reasoning_round_trips_and_omits_when_unset() {
        let default = Connection::new(CliKind::ClaudeCode, "sonnet");
        let default_json = serde_json::to_string(&default).expect("json");
        assert!(!default_json.contains("reasoning"), "{default_json}");
        let legacy: Connection = serde_json::from_str(r#"{"kind":"claudeCode","model":"sonnet"}"#).expect("legacy json");
        assert_eq!(legacy.reasoning, None);
        assert_eq!(legacy, default);

        let cleared = Connection::new(CliKind::Codex, "").with_reasoning("   ");
        assert_eq!(cleared.reasoning, None);

        let with_effort = Connection::new(CliKind::OpenCode, "provider/model").with_reasoning("  high  ");
        assert_eq!(with_effort.reasoning.as_deref(), Some("high"));
        let json = serde_json::to_string(&with_effort).expect("json");
        assert!(json.contains(r#""reasoning":"high""#), "{json}");
        let back: Connection = serde_json::from_str(&json).expect("round-trip");
        assert_eq!(back, with_effort);
    }

    #[test]
    fn read_file_refuses_an_oversized_file() {
        let dir = craft_testkit::temp::TempDir::new("agent-read-file").expect("dir");
        let large = dir.path().join("large");
        std::fs::File::create(&large).expect("file").set_len(MAX_READ_FILE_BYTES + 1).expect("length");
        assert!(read_file(&large).is_none());

        let small = dir.path().join("small");
        std::fs::write(&small, b"chat").expect("write");
        assert_eq!(read_file(&small).as_deref(), Some(&b"chat"[..]));
    }

    #[test]
    fn a_file_set_aside_takes_a_free_name_that_a_file_can_have() {
        let dir = craft_testkit::temp::TempDir::new("agent-set-aside").expect("dir");
        let path = dir.path().join("s".repeat(255));
        assert_eq!(set_aside(&path), Ok(None), "there is no file");
        for text in ["first", "second"] {
            std::fs::write(&path, text).expect("write");
            let aside = set_aside(&path).expect("renamed").expect("a new name");
            assert_eq!(std::fs::read_to_string(&aside).ok().as_deref(), Some(text));
            assert!(!path.exists());
        }
        assert_eq!(std::fs::read_dir(dir.path()).expect("dir").count(), 2, "the first file is not replaced");
    }

    #[test]
    fn a_damaged_file_is_named_without_its_text() {
        let error = parse_saved::<Vec<u8>>(br#"{"version":"a private chat"}"#).expect_err("damaged");
        assert!(error.contains("damaged") && !error.contains("private"), "{error}");
    }

    #[test]
    fn clipping_keeps_both_ends_and_stays_on_char_boundaries() {
        let s = format!("start{}end", "é".repeat(100));
        let out = clip(&s, 40);
        assert!(out.starts_with("start"));
        assert!(out.ends_with("end"));
        assert!(out.len() < s.len());
        for max in [0, 3, 10, 30, 40, 41, 100] {
            let text = "x".repeat(max + 1);
            assert!(clip(&text, max).len() <= max, "{max}: the marker fits inside the bound");
        }
    }

    /// Make the folder `dir`, where a new file or folder made without care can be read by others: on
    /// Windows by the Users group, on Unix by the usual file mode, and on macOS also by an entry of the
    /// folder's access control list.
    #[cfg(any(unix, windows))]
    pub(crate) fn shared_folder(dir: &Path) {
        std::fs::create_dir_all(dir).expect("dir");
        #[cfg(target_os = "macos")]
        craft_testkit::temp::share_new_entries(dir).expect("chmod");
        #[cfg(windows)]
        {
            let done = std::process::Command::new("icacls").arg(dir).args(["/grant", "*S-1-5-32-545:(OI)(CI)R"]).output().expect("icacls");
            assert!(done.status.success(), "{}", String::from_utf8_lossy(&done.stderr));
        }
    }

    /// Fail unless only the person can open `path`, a file or a folder.
    #[cfg(any(unix, windows))]
    pub(crate) fn assert_private(path: &Path) {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = std::fs::metadata(path).expect("metadata").permissions().mode();
            assert_eq!(mode & 0o077, 0, "{}: {mode:o}", path.display());
        }
        #[cfg(target_os = "macos")]
        assert!(!craft_owner_only::has_access_list(path).expect("access control list"), "{}", path.display());
        #[cfg(windows)]
        {
            use craft_platform::owner_only;
            let sddl = owner_only::sddl_of(path).expect("descriptor");
            assert_eq!(owner_only::foreign_access(&sddl, &owner_only::current_user_sid().expect("sid")), None, "{}: {sddl}", path.display());
        }
    }

    #[cfg(any(unix, windows))]
    #[test]
    fn a_private_write_is_readable_only_by_the_person_also_over_a_shared_file() {
        let dir = std::env::temp_dir().join(format!("craft-agent-shared-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        shared_folder(&dir);
        // The greatest length a file name can have.
        let path = dir.join("s".repeat(255));
        // As an earlier version left it.
        std::fs::write(&path, "old").expect("write");
        write_private(&path, b"new").expect("written");
        assert_eq!(std::fs::read_to_string(&path).ok().as_deref(), Some("new"));
        assert_private(&path);
        assert_eq!(std::fs::read_dir(&dir).expect("dir").count(), 1, "no temporary file is left");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Give the file `path` an access control list, as an earlier version could leave it.
    #[cfg(target_os = "macos")]
    pub(crate) fn share_file(path: &Path) {
        let done = std::process::Command::new("/bin/chmod").args(["+a", "everyone allow read"]).arg(path).status().expect("chmod");
        assert!(done.success() && craft_owner_only::has_access_list(path).expect("access control list"));
    }

    #[test]
    fn a_private_write_to_a_nonempty_folder_leaves_no_temporary_file() {
        let dir = std::env::temp_dir().join(format!("craft-agent-private-folder-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("chat.json");
        std::fs::create_dir_all(&path).unwrap();
        let file = path.join("keep.txt");
        std::fs::write(&file, b"keep").unwrap();

        let err = write_private(&path, b"new").unwrap_err();
        assert!(err.starts_with("can't replace the file:"), "{err}");
        assert!(path.is_dir());
        assert_eq!(std::fs::read(&file).unwrap(), b"keep");
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_private_file_error_names_the_kind_or_its_own_text() {
        let missing = std::io::Error::new(std::io::ErrorKind::NotFound, "C:\\Users\\someone\\session.json");
        assert_eq!(private_error(&missing), std::io::ErrorKind::NotFound.to_string());
        assert_eq!(private_error(&std::io::Error::other("no access lists")), "no access lists");
    }

    #[test]
    fn a_private_write_never_writes_into_a_file_left_at_a_temporary_name() {
        let dir = std::env::temp_dir().join(format!("craft-agent-private-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("dir");
        let path = dir.join("chat.json");
        // Someone else's files where an earlier version put its temporary file, and at the first names
        // this process uses.
        let own = (0..4).map(|n| dir.join(format!(".craft-agent.{}-{n}.tmp", std::process::id())));
        let planted: Vec<PathBuf> = std::iter::once(dir.join("chat.json.tmp")).chain(own).collect();
        for p in &planted {
            std::fs::write(p, "theirs").expect("write");
        }
        write_private(&path, b"mine").expect("written");
        assert_eq!(std::fs::read_to_string(&path).ok().as_deref(), Some("mine"));
        for p in &planted {
            assert_eq!(std::fs::read_to_string(p).ok().as_deref(), Some("theirs"), "{}", p.display());
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_missing_file_is_absent_and_one_that_cant_be_reached_is_present() {
        let dir = std::env::temp_dir().join(format!("craft-agent-present-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("dir");
        let file = dir.join("file.txt");
        std::fs::write(&file, b"x").expect("write");
        assert!(present(&file));
        assert!(!present(&dir.join("missing.json")));
        // Below a regular file the error is another one than for a missing file, except on Windows.
        #[cfg(unix)]
        assert!(present(&file.join("child")), "reading it names the error");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
