//! The chat panel: the conversation with the agent, the agent and model pickers, the approval
//! cards and the composer.
//!
//! The app keeps an [`AgentPanelState`] beside its window (it owns the agent thread and the bridge),
//! calls [`AgentPanelState::serve`] every frame with its [`AgentTools`] and the agent folders, and
//! shows the panel with [`AgentPanel`] where it docks it:
//!
//! ```ignore
//! state.serve(ui.ctx(), &mut tools, &roots);
//! let out = AgentPanel::new(&mut state).show(ui, &mut tools);
//! for card in out.cards {
//!     app.show_card(card); // what a tool result asked to show (`Shown::App`)
//! }
//! ```
//!
//! Every word goes through [`AgentWords`]; colours, sizes and type come from the components'
//! theme tokens. Tab reaches the pickers, New chat, the answers (as selectable text), the approval
//! cards' Allow and Deny, the composer and Send or Stop. The end of a turn, an error and an
//! approval request are announced through the live region.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, TryRecvError};

use craft_theme::variant::Tone;
use craft_ui::buttons::Button;
use craft_ui::choice::Checkbox;
use craft_ui::contract::{Bind, Entry as Choice, FieldLayout, NoValue, Outcome, Pattern, Props as _, Scroll, Show as _, ShowContainer as _, Sizing};
use craft_ui::display::{Shade, Spinner, Text};
use craft_ui::form::Field;
use craft_ui::layout_components::{Row, Stack};
use craft_ui::notices::{Notice, NoticeAction, NoticeLayout};
use craft_ui::pickers::Select;
use craft_ui::primitives::SubmitKey;
use craft_ui::runtime::access::{Politeness, announce};
use craft_ui::runtime::env::{Env, Label};
use craft_ui::style::TypeRole;
use craft_ui::text::{SelectableText, TextField};
use egui::{Response, Ui};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::bridge::{self, Bridge};
use crate::tools::{AgentContext, AgentTools, Shown};
use crate::{ChatEvent, CliKind, Connection, Permission, Roots, Status, Usage, Worker};

craft_ui::words! {
    /// The agent panel's words, English by default. `{program}` is a command-line agent's name
    /// (Claude Code, Codex, OpenCode), `{command}` a command to type in a terminal, `{title}` a tool
    /// card's title, `{tool}` a tool's name, `{reason}` why it asks and `{error}` what went wrong.
    #[non_exhaustive]
    pub struct AgentWords {
        title: "agent.title" = "Agent";
        program: "agent.program" = "Agent program";
        model: "agent.model" = "Model";
        default_model: "agent.defaultModel" = "Default model";
        new_chat: "agent.newChat" = "New chat";
        ask_first: "agent.askFirst" = "Ask before actions outside the document";
        message: "agent.message" = "Message to the agent";
        placeholder: "agent.placeholder" = "Ask the agent to work on this document";
        send: "agent.send" = "Send";
        stop: "agent.stop" = "Stop";
        you: "agent.you" = "You";
        answer: "agent.answer" = "Agent answer";
        code: "agent.code" = "Code";
        working: "agent.working" = "Working…";
        finished: "agent.finished" = "The agent finished.";
        stopped: "agent.stopped" = "Stopped.";
        failed: template "agent.failed" = "The agent stopped with an error: {error}";
        allow: "agent.allow" = "Allow";
        deny: "agent.deny" = "Deny";
        asks: template "agent.asks" = "The agent asks to run {tool}: it {reason}.";
        tool_running: template "agent.toolRunning" = "{title}: running";
        tool_done: template "agent.toolDone" = "{title}: done";
        tool_failed: template "agent.toolFailed" = "{title}: failed";
        checking: "agent.checking" = "Looking for the agent programs on this computer…";
        missing: template "agent.missing" = "{program} is not installed on this computer. Install it in a terminal with: {command}";
        signed_out: template "agent.signedOut" = "{program} is not signed in. Sign in in a terminal with: {command}";
        unsupported: "agent.unsupported" = "Agent programs run only in the desktop app.";
        empty: template "agent.empty" = "Ask the agent to work on the open document. It runs {program} with your own sign-in.";
        read_only: "agent.readOnly" = "The agent only reads now: it does not change the document.";
        try_again: "agent.tryAgain" = "Try again";
        clear_failed: template "agent.clearFailed" = "The chat could not be cleared: {error}";
        save_failed: template "agent.saveFailed" = "The chat could not be saved: {error}";
        last_save_failed: template "agent.lastSaveFailed" = "The last chat could not be saved: {error}";
        memory_save_failed: template "agent.memorySaveFailed" = "The agent may not remember all of this chat when it is opened again: {error}";
        earlier_memory_save_failed: template "agent.earlierMemorySaveFailed" = "The agent may not remember all of an earlier chat when it is opened again: {error}";
        read_failed: template "agent.readFailed" = "The saved chat could not be opened: {error}. Its file is kept.";
        memory_read_failed: template "agent.memoryReadFailed" = "The agent does not remember this chat: {error}";
        thread_ended: "agent.threadEnded" = "The agent stopped unexpectedly. Start a new chat to go on.";
        usage: template "agent.usage" = "{input} tokens in, {output} out";
    }
}

/// How a tool card's call went.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub enum ToolState {
    Running,
    Ok,
    Failed,
}

/// One line of the conversation, as it is saved.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub enum Entry {
    /// What the person sent.
    User(String),
    /// The agent's answer, streamed.
    Assistant(String),
    /// A tool call: its title, a one-line summary of its result and how it went.
    Tool { title: String, summary: String, state: ToolState },
    /// A remark of the panel's own ("Stopped.").
    Note(String),
    /// A turn that failed: the program is missing or signed out, or it reported an error.
    Error(String),
    /// Code a tool result showed whole.
    Code { language: String, code: String },
}

/// A call waiting for the person's Allow.
struct Approval {
    /// The call's id, which its expiry names.
    id: String,
    name: String,
    reason: String,
    detail: String,
    reply: Sender<bool>,
}

/// The saved transcript of one conversation.
#[derive(Serialize, Deserialize)]
struct TranscriptFile {
    version: u32,
    entries: Vec<Entry>,
    #[serde(default)]
    connection: Connection,
    /// The chat's id, which `session.json` repeats: a conversation with another one is not this chat's. A
    /// chat saved by an earlier version has none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    chat: Option<u64>,
}

/// An id for a new chat, unlike that of any other chat saved in its folder. None on the web, which saves no
/// chats, and when the system has no random numbers: the chat is then saved as an earlier version did.
fn new_chat_id() -> Option<u64> {
    #[cfg(not(target_arch = "wasm32"))]
    let id = getrandom::u64().map_err(|e| log::warn!("no random number for the chat's id: {e}")).ok();
    #[cfg(target_arch = "wasm32")]
    let id = None;
    id
}

/// The installed programs, as last checked.
type StatusCheck = Receiver<Vec<(CliKind, Status)>>;

/// The models a program offers, as it is asked (off the UI thread).
type ModelCheck = (CliKind, Receiver<Vec<String>>);

/// The panel's state, kept by the app beside its window between frames.
pub struct AgentPanelState {
    context: Arc<dyn AgentContext>,
    connection: Connection,
    permission: Permission,
    entries: Vec<Entry>,
    draft: String,
    running: bool,
    approvals: Vec<Approval>,
    statuses: HashMap<CliKind, Status>,
    checking: Option<StatusCheck>,
    models: Vec<String>,
    /// The chosen program's own model list, while it is asked.
    asking_models: Option<ModelCheck>,
    /// The window, so a look that ends off the UI thread can ask it for a frame.
    repaint: Option<egui::Context>,
    /// The words the panel was last shown in, for what events say between frames.
    words: Arc<AgentWords>,
    /// The turns the person left (a new chat, another document) that still end on the agent thread:
    /// their events up to their ends belong to conversations that are gone.
    discarding: usize,
    worker: Option<Worker>,
    bridge: Option<Bridge>,
    /// The folder the conversation is saved in (`transcript.json` and `session.json`), or none.
    folder: Option<PathBuf>,
    read_only: bool,
    usage: Usage,
    /// What tool results asked the app to show, until it takes them.
    cards: Vec<Value>,
    /// What the live region says next, set while events are applied (outside drawing).
    say: Vec<(String, Politeness)>,
    /// The agent thread ended on its own (a panic): said once.
    thread_ended: bool,
    /// Why the last New chat could not clear the saved chat, or why this chat could not be saved when
    /// a turn ended or the one before it when the person left it: shown under the conversation until
    /// the next request or chat, without the Try again of a failed request.
    chat_file_failed: Vec<String>,
    /// Why the chat saved in `folder` could not be read, shown like `chat_file_failed`. It is put into
    /// words when it is drawn: an app opens its first chat before the panel has the person's language.
    read_failed: Option<String>,
    /// `read_failed` is still to be announced, once the panel is shown.
    say_read_failed: bool,
    /// The file in `folder` could not be read and is still there: an empty chat is not saved over it, and
    /// any other chat sets it aside first.
    unread: std::cell::Cell<bool>,
    /// The program's conversation in `folder` was not read back and is still there: New chat renames its
    /// file before it clears the transcript.
    session_unread: bool,
    /// The id of this chat, saved in both of its files.
    chat: Option<u64>,
    /// The id this chat gets if its saved conversation can't be read, so that the file is not resumed
    /// after a turn that could not rename it. None when no conversation is resumed.
    other_chat: Option<u64>,
    /// Which of the two ids the resumed chat goes on under, shared with the agent thread.
    resumed_as: crate::ResumedAs,
    /// The agent thread was told to go on with this chat's program conversation, so it may still say that
    /// it could not read it.
    resuming: bool,
}

impl AgentPanelState {
    /// The panel of an app described by `context`, running Claude Code with its default model until
    /// the person picks another.
    pub fn new(context: Arc<dyn AgentContext>) -> Self {
        Self {
            context,
            connection: Connection::default(),
            permission: Permission::Ask,
            entries: Vec::new(),
            draft: String::new(),
            running: false,
            approvals: Vec::new(),
            statuses: HashMap::new(),
            checking: None,
            models: CliKind::ClaudeCode.models().iter().map(|m| (*m).to_string()).collect(),
            asking_models: None,
            repaint: None,
            words: Arc::new(AgentWords::default()),
            discarding: 0,
            worker: None,
            bridge: None,
            folder: None,
            read_only: false,
            usage: Usage::default(),
            cards: Vec::new(),
            say: Vec::new(),
            thread_ended: false,
            chat_file_failed: Vec::new(),
            read_failed: None,
            say_read_failed: false,
            unread: std::cell::Cell::new(false),
            session_unread: false,
            chat: None,
            other_chat: None,
            resumed_as: crate::ResumedAs::default(),
            resuming: false,
        }
    }

    /// The conversation so far.
    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }

    /// Whether a turn is running.
    pub fn running(&self) -> bool {
        self.running
    }

    /// The program and model the next turn runs.
    pub fn connection(&self) -> &Connection {
        &self.connection
    }

    /// How many calls wait for the person's Allow.
    pub fn waiting_approvals(&self) -> usize {
        self.approvals.len()
    }

    /// Run `connection` from the next turn on; another program starts a new conversation there.
    pub fn set_connection(&mut self, connection: Connection) {
        if connection.kind != self.connection.kind {
            self.ask_models(connection.kind);
            self.check_programs();
        }
        if let Some(w) = &self.worker {
            let _ = w.set_connection(connection.clone());
        }
        self.connection = connection;
    }

    /// Ask before what the app names, or run everything at once (still inside the agent folders).
    pub fn set_permission(&mut self, permission: Permission) {
        self.permission = permission;
        if let Some(w) = &self.worker {
            w.set_permission(permission);
        }
    }

    pub fn permission(&self) -> Permission {
        self.permission
    }

    /// The app's read-only mode on or off: the next turn gets the read-only tool set.
    pub fn set_read_only(&mut self, on: bool) {
        self.read_only = on;
        if let Some(w) = &self.worker {
            w.set_read_only(on);
        }
    }

    /// Save the conversation in `folder` from now on (the document's chat), reading back the one
    /// saved there with the program and model it ran; `None` keeps it in memory only. A running
    /// turn is stopped. When the chat left behind can't be saved, the panel says so under the next one.
    ///
    /// When the saved chat can't be read (it is damaged, over 64 MiB or written by another version, or the
    /// system refuses it), the panel says why and shows an empty chat. The file stays as it is until a chat
    /// with a request in it is saved or [`new_chat`](Self::new_chat) is called. It is then renamed to a
    /// free name beside it, such as `transcript.unread-1.json`. The program's conversation is renamed when
    /// its turn ends or the new chat starts. One that can't be renamed is kept, and not resumed when the
    /// chat is opened again.
    ///
    /// On macOS a transcript whose mode lets only its owner use it loses its access control list.
    /// The transcript is still restored if the list can't be removed.
    pub fn set_folder(&mut self, folder: Option<PathBuf>) {
        let earlier = self.take_queued();
        self.leave_turn();
        // An empty chat in memory is only passed through when one document closes and the next one
        // opens: what is said there of the chat before it still counts.
        if self.folder.is_some() || !self.entries.is_empty() {
            self.chat_file_failed.clear();
        }
        for event in earlier {
            self.take(event);
        }
        if let Err(e) = self.write_transcript() {
            log::warn!("{e}");
            if !self.entries.is_empty() && !self.transcript_is_saved() {
                let line = self.words.last_save_failed.fill(&[("error", &e)]);
                self.show_file_error(line);
            }
        }
        self.folder = folder;
        self.entries.clear();
        self.usage = Usage::default();
        self.clear_read_failed();
        self.unread.set(false);
        self.session_unread = false;
        self.chat = new_chat_id();
        let mut connection = None;
        if let Some(path) = self.transcript_path() {
            match read_transcript(&path) {
                Ok(None) => {}
                Ok(Some((saved, file))) => {
                    crate::drop_access_list(&path, &saved);
                    if !file.entries.is_empty() {
                        self.chat = file.chat;
                    }
                    self.entries = file.entries;
                    connection = Some(file.connection);
                }
                Err(e) => {
                    log::warn!("can't open the saved chat: {e}");
                    self.unread.set(true);
                    self.session_unread = true;
                    self.read_failed = Some(e);
                    self.say_read_failed = true;
                }
            }
        }
        self.open_session();
        // After the history: the program's conversation read back belongs to this connection.
        if let Some(connection) = connection {
            self.set_connection(connection);
        }
    }

    /// Move the agent thread, if there is one, to the program's conversation of this chat.
    fn open_session(&mut self) {
        // An empty chat resumes nothing, even if an older program session was left on disk (a new chat
        // whose reset of the session file did not get there, or one made before the thread ran).
        let chat = self.chat;
        self.resuming = !self.unread.get() && !self.entries.is_empty();
        self.other_chat = if self.resuming { new_chat_id() } else { None };
        self.resumed_as = crate::ResumedAs::default();
        let start = match (self.unread.get(), self.resuming) {
            (true, _) => crate::Start::KeepFile { chat },
            (false, false) => crate::Start::Empty { chat },
            (false, true) => crate::Start::Resume { chat, otherwise: self.other_chat, resumed_as: self.resumed_as.clone() },
        };
        if let Some(w) = &self.worker {
            let _ = w.start_history(self.session_path(), start);
        }
    }

    fn clear_read_failed(&mut self) {
        self.read_failed = None;
        self.say_read_failed = false;
    }

    fn transcript_path(&self) -> Option<PathBuf> {
        self.folder.as_ref().map(|f| f.join("transcript.json"))
    }

    fn session_path(&self) -> Option<PathBuf> {
        self.folder.as_ref().map(|f| f.join("session.json"))
    }

    /// Whether the program's conversation in the folder is this chat's, or there is none.
    fn session_belongs(&self) -> bool {
        self.session_path().is_none_or(|path| crate::session::belongs(&path, self.chat))
    }

    /// Go on under the id that the agent thread uses for the resumed conversation. When it has not read the
    /// saved one yet, the file as it is now decides, and the agent thread goes by that. The person leaves
    /// the chat then, and its turn is stopped before the program starts.
    fn use_resumed_id(&mut self) {
        if self.resuming {
            let id = *self.resumed_as.get_or_init(|| {
                let unread = self.session_unread || !self.session_belongs();
                if unread { self.other_chat } else { self.chat }
            });
            self.chat = id;
        }
    }

    /// Save the transcript, when the conversation has a folder. An empty chat is not saved over a file
    /// that could not be read.
    pub fn save(&self) {
        if let Err(e) = self.write_transcript() {
            log::warn!("{e}");
        }
    }

    fn write_transcript(&self) -> Result<(), String> {
        if self.unread.get() && self.entries.is_empty() {
            return Ok(());
        }
        let Some(path) = self.transcript_path() else { return Ok(()) };
        let file = TranscriptFile { version: 1, entries: self.entries.clone(), connection: self.connection.clone(), chat: self.chat };
        let bytes = serde_json::to_vec(&file).map_err(|e| format!("can't encode the chat: {e}"))?;
        crate::check_size(&bytes)?;
        self.set_unread_aside(&path)?;
        crate::write_private(&path, &bytes)
    }

    /// Give the file that could not be read another name, so a chat can be saved at `path`.
    fn set_unread_aside(&self, path: &Path) -> Result<(), String> {
        if self.unread.get() {
            crate::set_aside(path)?;
            self.unread.set(false);
        }
        Ok(())
    }

    /// Whether the saved transcript already holds the conversation as it is now.
    fn transcript_is_saved(&self) -> bool {
        self.transcript_path()
            .and_then(|path| read_transcript(&path).ok().flatten())
            .is_some_and(|(_, file)| file.entries == self.entries && file.connection == self.connection)
    }

    /// Show `line` under the conversation and announce it.
    fn show_file_error(&mut self, line: String) {
        self.say.push((line.clone(), Politeness::Assertive));
        if !self.chat_file_failed.contains(&line) {
            self.chat_file_failed.push(line);
        }
    }

    /// Look for the programs again (off the UI thread); the panel shows what it finds.
    pub fn check_programs(&mut self) {
        let (tx, rx) = std::sync::mpsc::channel();
        let repaint = self.repaint.clone();
        let spawned = std::thread::Builder::new().name("craft-agent-check".into()).spawn(move || {
            let found: Vec<(CliKind, Status)> = CliKind::ALL.iter().map(|k| (*k, crate::status(*k))).collect();
            let _ = tx.send(found);
            if let Some(ctx) = repaint {
                ctx.request_repaint();
            }
        });
        if spawned.is_ok() {
            self.checking = Some(rx);
        }
    }

    /// Offer `kind`'s preset models now and its own list once it answered (off the UI thread: it
    /// runs the program).
    fn ask_models(&mut self, kind: CliKind) {
        self.models = kind.models().iter().map(|m| (*m).to_string()).collect();
        let (tx, rx) = std::sync::mpsc::channel();
        let repaint = self.repaint.clone();
        let spawned = std::thread::Builder::new().name("craft-agent-models".into()).spawn(move || {
            let _ = tx.send(crate::models(kind));
            if let Some(ctx) = repaint {
                ctx.request_repaint();
            }
        });
        self.asking_models = spawned.is_ok().then_some((kind, rx));
    }

    /// What the panel knows of `kind`'s program; `None` while it was not looked for.
    pub fn status(&self, kind: CliKind) -> Option<&Status> {
        self.statuses.get(&kind)
    }

    /// Run the agent's waiting tool calls with `tools`, each confined to `roots` (the agent
    /// folders), and take in what the agent reported. Call it every frame, the panel shown or not.
    pub fn serve(&mut self, ctx: &egui::Context, tools: &mut dyn AgentTools, roots: &Roots) {
        self.repaint = Some(ctx.clone());
        if let Some((kind, rx)) = &self.asking_models {
            match rx.try_recv() {
                Ok(models) => {
                    // Only the program still chosen: a list that comes after a switch is no use.
                    if *kind == self.connection.kind {
                        self.models = models;
                    }
                    self.asking_models = None;
                }
                Err(TryRecvError::Disconnected) => self.asking_models = None,
                Err(TryRecvError::Empty) => {}
            }
        }
        if let Some(rx) = &self.checking {
            match rx.try_recv() {
                Ok(found) => {
                    self.statuses = found.into_iter().collect();
                    self.checking = None;
                }
                Err(TryRecvError::Disconnected) => self.checking = None,
                Err(TryRecvError::Empty) => {}
            }
        }
        if let Some(bridge) = &self.bridge {
            bridge.serve(tools, roots);
        }
        let mut events = Vec::new();
        if let Some(w) = &self.worker {
            while let Ok(e) = w.events.try_recv() {
                events.push(e);
            }
        }
        for e in events {
            self.take(e);
        }
        if let Some(w) = &self.worker
            && !w.alive()
            && !self.thread_ended
        {
            self.thread_ended = true;
            self.running = false;
            self.discarding = 0;
            self.deny_all();
            unfinished_tools_failed(&mut self.entries);
        }
        for (text, politeness) in self.say.drain(..) {
            announce(ctx, text, politeness);
        }
    }

    /// Take one event from the agent thread: the ones of the turns the person left are dropped (an
    /// Allow they ask for is refused) up to their ends. What it says of a chat it moved away from always
    /// counts.
    fn take(&mut self, event: ChatEvent) {
        if self.discarding == 0 || matches!(event, ChatEvent::Unsaved { left: true, .. }) {
            self.apply(event);
            return;
        }
        match event {
            ChatEvent::Permission { reply, .. } => {
                let _ = reply.send(false);
            }
            ChatEvent::Done { .. } => self.discarding -= 1,
            _ => {}
        }
    }

    /// Apply one event from the agent thread.
    fn apply(&mut self, event: ChatEvent) {
        let words = self.words.clone();
        match event {
            ChatEvent::Text(t) => {
                if let Some(Entry::Assistant(text)) = self.entries.last_mut() {
                    text.push_str(&t);
                } else {
                    self.entries.push(Entry::Assistant(t));
                }
            }
            ChatEvent::ToolStart { name, args, .. } => {
                self.drop_empty_answer();
                let title = self.context.tool_title(&name, &args);
                self.entries.push(Entry::Tool { title, summary: String::new(), state: ToolState::Running });
            }
            ChatEvent::ToolEnd { ok, title, text, .. } => {
                let state = if ok { ToolState::Ok } else { ToolState::Failed };
                let running = self.entries.iter().rposition(|e| matches!(e, Entry::Tool { state: ToolState::Running, .. }));
                match running.and_then(|i| self.entries.get_mut(i)) {
                    Some(Entry::Tool { state: s, summary, title: t, .. }) => {
                        *s = state;
                        *summary = text;
                        if !title.is_empty() {
                            *t = title;
                        }
                    }
                    _ => self.entries.push(Entry::Tool { title, summary: text, state }),
                }
            }
            // A call that asks after its turn ended can't be answered from the panel any more.
            ChatEvent::Permission { reply, .. } if !self.running => {
                let _ = reply.send(false);
            }
            ChatEvent::Permission { id, name, args, reason, reply } => {
                self.say.push((words.asks.fill(&[("tool", &name), ("reason", &reason)]), Politeness::Assertive));
                self.approvals.push(Approval { id, name, reason, detail: crate::approval_detail(&args), reply });
            }
            ChatEvent::PermissionExpired { id } => {
                if let Some(i) = self.approvals.iter().position(|a| a.id == id) {
                    self.approvals.remove(i);
                }
            }
            ChatEvent::Shown(Shown::Code { language, code }) => self.entries.push(Entry::Code { language, code }),
            ChatEvent::Shown(Shown::App(card)) => self.cards.push(card),
            ChatEvent::Usage(u) => self.usage = u,
            ChatEvent::Error(e) => {
                self.drop_empty_answer();
                self.say.push((words.failed.fill(&[("error", &e)]), Politeness::Assertive));
                self.entries.push(Entry::Error(e));
            }
            ChatEvent::Unsaved { error, left } => {
                let text = if left { &words.earlier_memory_save_failed } else { &words.memory_save_failed };
                self.show_file_error(text.fill(&[("error", &error)]));
            }
            // Only for the chat that is still shown: the person may have left it or started a new one.
            ChatEvent::Unread { path, error } => {
                if self.resuming && self.session_path().as_deref() == Some(path.as_path()) {
                    self.session_unread = true;
                    self.show_file_error(words.memory_read_failed.fill(&[("error", &error)]));
                }
            }
            ChatEvent::Done { stopped } => {
                let failed = matches!(self.entries.last(), Some(Entry::Error(_)));
                self.running = false;
                // The agent thread saved this turn's conversation. It set an unread one aside for it, or
                // could not: that file is still another chat's then.
                if self.session_unread {
                    self.use_resumed_id();
                    self.session_unread = !self.session_belongs();
                }
                self.drop_empty_answer();
                // A tool still running when the turn ended did not finish.
                unfinished_tools_failed(&mut self.entries);
                // Calls still waiting can't be answered any more.
                self.deny_all();
                if stopped {
                    self.entries.push(Entry::Note(words.stopped.as_str().to_owned()));
                    self.say.push((words.stopped.as_str().to_owned(), Politeness::Polite));
                } else if !failed {
                    self.say.push((words.finished.as_str().to_owned(), Politeness::Polite));
                }
                if let Err(e) = self.write_transcript() {
                    log::warn!("{e}");
                    self.show_file_error(words.save_failed.fill(&[("error", &e)]));
                }
            }
        }
    }

    fn drop_empty_answer(&mut self) {
        if matches!(self.entries.last(), Some(Entry::Assistant(t)) if t.trim().is_empty()) {
            self.entries.pop();
        }
    }

    /// Send `text` as the next request, with the app's document summary `context` before it. Starts
    /// the agent thread on the first request. Refused while a turn runs or for empty text.
    pub fn send(&mut self, ctx: &egui::Context, text: &str, context: Option<String>) -> Result<(), String> {
        let text = text.trim();
        if text.is_empty() {
            return Err("there is nothing to send".into());
        }
        if self.running {
            return Err("the agent is still working on the last request".into());
        }
        if self.worker.as_ref().is_none_or(|w| !w.alive()) {
            self.start(ctx);
        }
        let worker = self.worker.as_ref().ok_or_else(|| "the agent could not start".to_string())?;
        worker.send_turn(text.to_string(), context, Vec::new(), self.read_only)?;
        self.entries.push(Entry::User(text.to_string()));
        self.running = true;
        self.thread_ended = false;
        self.chat_file_failed.clear();
        self.clear_read_failed();
        Ok(())
    }

    fn start(&mut self, ctx: &egui::Context) {
        let wake: Arc<dyn Fn() + Send + Sync> = {
            let ctx = ctx.clone();
            Arc::new(move || ctx.request_repaint())
        };
        let (bridge, remote) = bridge::pair(wake.clone());
        let worker = Worker::spawn(self.connection.clone(), self.context.clone(), remote, wake);
        worker.set_permission(self.permission);
        worker.set_read_only(self.read_only);
        self.bridge = Some(bridge);
        self.worker = Some(worker);
        self.open_session();
        // A new event stream: nothing of the turns left on the old worker comes through it.
        self.discarding = 0;
    }

    /// Stop the running turn (the program is ended) and deny what waits for an Allow.
    pub fn stop(&mut self) {
        if let Some(w) = &self.worker {
            w.stop();
        }
        self.deny_all();
    }

    /// Stop the running turn and drop what it still reports: the person left its conversation.
    fn leave_turn(&mut self) {
        self.stop();
        if self.running {
            self.running = false;
            self.discarding += 1;
            // What the agent thread found in the saved conversation may still be on its way.
            self.use_resumed_id();
            // The left turn's end is dropped, so its cards are closed here.
            unfinished_tools_failed(&mut self.entries);
        }
    }

    /// Take in what the agent thread has already reported of the chat the person leaves, so that chat
    /// is saved with it. It is not announced, and its cards are not shown: another chat comes on screen.
    /// Returned are the events about chats left before this one.
    fn take_queued(&mut self) -> Vec<ChatEvent> {
        let queued: Vec<ChatEvent> = self.worker.iter().flat_map(|w| w.events.try_iter()).collect();
        let (said, cards) = (self.say.len(), self.cards.len());
        let mut earlier = Vec::new();
        for event in queued {
            if matches!(event, ChatEvent::Unsaved { left: true, .. }) {
                earlier.push(event);
            } else {
                self.take(event);
            }
        }
        self.say.truncate(said);
        self.cards.truncate(cards);
        earlier
    }

    /// Start a new conversation; a running turn is stopped. A saved chat that could not be read is
    /// renamed, not cleared. If it can't be renamed or the transcript can't be cleared, the chat stays on
    /// screen with the error, a running turn goes on, and the program's conversation and token counts are
    /// kept.
    pub fn new_chat(&mut self) {
        let old = std::mem::take(&mut self.entries);
        let set_aside = self.set_unread_chat_aside();
        let chat = std::mem::replace(&mut self.chat, new_chat_id());
        if let Err(e) = set_aside.and_then(|()| self.write_transcript()) {
            self.entries = old;
            self.chat = chat;
            let line = self.words.clear_failed.fill(&[("error", &e)]);
            self.show_file_error(line);
            return;
        }
        self.chat_file_failed.clear();
        self.clear_read_failed();
        self.resuming = false;
        self.other_chat = None;
        self.leave_turn();
        self.usage = Usage::default();
        if let Some(w) = &self.worker {
            let _ = w.clear_for(self.chat);
        }
    }

    /// Give the files of this chat that could not be read other names. An error leaves both in place, so
    /// a new transcript is never saved beside the conversation of an older chat.
    fn set_unread_chat_aside(&mut self) -> Result<(), String> {
        let (Some(transcript), Some(session)) = (self.transcript_path(), self.session_path()) else { return Ok(()) };
        // The transcript first: only the panel writes it, so it can be put back. The agent thread may
        // save a turn's conversation at any time.
        let moved = if self.unread.get() { crate::set_aside(&transcript)? } else { None };
        // The file itself is read here too: what the agent thread says of it, or its save of a turn in the
        // file's place, may not have been taken in yet.
        let resumed_as = self.resumed_as.get().copied();
        let own = |file: &Path| {
            let is_of = |chat| crate::session::belongs(file, chat);
            match (self.session_unread, self.resuming) {
                (true, resuming) => {
                    let id = if resuming { resumed_as.unwrap_or(self.other_chat) } else { self.chat };
                    id.is_some_and(|chat| is_of(Some(chat)))
                }
                (false, true) => match resumed_as {
                    Some(id) => is_of(id),
                    None => is_of(self.chat) || self.other_chat.is_some_and(|other| is_of(Some(other))),
                },
                // A chat that began empty left an older conversation there only to be cleared.
                (false, false) => is_of(None),
            }
        };
        if let Err(error) = set_aside_unless(&session, own) {
            if let Some(moved) = moved
                && let Err(error) = put_back(&moved, &transcript)
            {
                log::warn!("{error}");
            }
            return Err(error);
        }
        self.unread.set(false);
        if self.session_unread {
            // In case the transcript can't be cleared and the chat goes on.
            self.use_resumed_id();
        }
        self.session_unread = false;
        Ok(())
    }

    /// Answer the call waiting at `index`: run it (`allow`) or refuse it.
    pub fn answer(&mut self, index: usize, allow: bool) {
        if index < self.approvals.len() {
            let a = self.approvals.remove(index);
            let _ = a.reply.send(allow);
        }
    }

    fn deny_all(&mut self) {
        for a in self.approvals.drain(..) {
            let _ = a.reply.send(false);
        }
    }

    /// The bridge of the agent thread started last, taken out, for an app whose tools wait for its
    /// window themselves (they post work to the UI thread and wait for its answer): it answers the
    /// bridge from a thread of its own with [`Bridge::serve_wait`], as [`serve`](Self::serve) on the UI
    /// thread would wait for itself. Once it is taken, `serve` answers no calls; each new agent thread
    /// (the first request, a new one after the last ended) brings a new bridge to take. After the
    /// agent thread it served is gone, the serving thread's `serve_wait` answers `None` once the MCP
    /// connections of its last turn have closed too: at once when the program closed them, else when
    /// they time out idle (up to 15 minutes). Until then it answers `Some(0)` at each timeout.
    pub fn take_bridge(&mut self) -> Option<Bridge> {
        self.bridge.take()
    }

    /// The cards tool results asked the app to show ([`Shown::App`]), taken out.
    pub fn take_cards(&mut self) -> Vec<Value> {
        std::mem::take(&mut self.cards)
    }
}

impl Drop for AgentPanelState {
    fn drop(&mut self) {
        self.take_queued();
        self.leave_turn();
        self.save();
    }
}

/// Give the file at `path` another name unless it is the chat's `own`. The agent thread can save a turn there after the
/// file was read and before it is renamed, so the renamed file is read again, and the chat's own one is put back.
fn set_aside_unless(path: &Path, own: impl Fn(&Path) -> bool) -> Result<(), String> {
    if own(path) {
        return Ok(());
    }
    if let Some(aside) = crate::set_aside(path)?
        && own(&aside)
    {
        put_back(&aside, path)?;
    }
    Ok(())
}

/// Give the file `aside` its name `path` back. A file saved at `path` since is newer: it stays, and `aside` stays beside
/// it.
fn put_back(aside: &Path, path: &Path) -> Result<(), String> {
    put_back_with(&craft_atomic::RealFs, aside, path)
}

/// [`put_back`] through `fs`. The agent thread saves nothing in the meantime.
fn put_back_with(fs: &dyn craft_atomic::AtomicFs, aside: &Path, path: &Path) -> Result<(), String> {
    let _saves = crate::session::lock_saves();
    match craft_atomic::rename_new_custom(fs, aside, path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Ok(()),
        Err(e) => Err(format!("can't put the saved chat back: {}", crate::private_error(&e))),
    }
}

/// What the panel did this pass.
#[derive(Debug)]
#[non_exhaustive]
#[must_use]
pub struct AgentPanelOutput {
    /// The panel's response.
    pub response: Response,
    /// The cards tool results asked the app to show since the last pass ([`Shown::App`]).
    pub cards: Vec<Value>,
    /// A request was sent this pass.
    pub sent: bool,
}

impl Outcome for AgentPanelOutput {
    type Value = NoValue;

    fn response(&self) -> &Response {
        &self.response
    }
}

/// The agent panel over an [`AgentPanelState`]: from the top, the agent program and model pickers,
/// New chat and the Ask-first switch; the conversation (scrolling, kept at its end as it grows):
/// the person's requests, the agent's answers as selectable text, a card per tool call whose state
/// reads in words ("…: done"), code blocks, errors with Try again, the approval cards with Allow and
/// Deny, and Working… while a turn runs; then the composer (Enter sends, Shift+Enter breaks the
/// line) with Send, or Stop while a turn runs.
#[derive(Pattern)]
pub struct AgentPanel<'a> {
    label: Label,
    state: &'a mut AgentPanelState,
}

impl<'a> AgentPanel<'a> {
    pub fn new(state: &'a mut AgentPanelState) -> Self {
        AgentPanel { label: Label::Empty, state }
    }

    /// Shows the panel; `tools` gives the document summary a request carries.
    pub fn show(self, ui: &mut Ui, tools: &mut dyn AgentTools) -> AgentPanelOutput {
        let AgentPanel { label, state } = self;
        let words = Env::of(ui).words::<AgentWords>();
        state.words = words.clone();
        state.repaint = Some(ui.ctx().clone());
        let label = if matches!(label, Label::Empty) { words.title.clone() } else { label };
        if state.statuses.is_empty() && state.checking.is_none() {
            state.check_programs();
        }
        let mut sent = false;
        let shown = Stack::new().label(label).fill().show(ui, |ui, _| {
            header(ui, state, &words);
            Stack::new().label(words.title.clone()).fill().scroll(Scroll::vertical().anchored_end()).show(ui, |ui, _| {
                conversation(ui, state, &words);
            });
            sent = composer(ui, state, &words, tools);
        });
        AgentPanelOutput { response: shown.output, cards: state.take_cards(), sent }
    }
}

/// The pickers, New chat and the Ask-first switch.
fn header(ui: &mut Ui, state: &mut AgentPanelState, words: &AgentWords) {
    let programs: Vec<Choice<CliKind>> = CliKind::ALL.iter().map(|k| Choice::new(*k, Label::from(k.label().to_string()))).collect();
    let mut models: Vec<Choice<String>> = vec![Choice::new(String::new(), words.default_model.clone())];
    models.extend(state.models.iter().map(|m| Choice::new(m.clone(), Label::from(m.clone()))));
    let kind = state.connection.kind;
    let model = state.connection.model.clone();
    let mut picked_kind = None;
    let mut picked_model = None;
    let mut new_chat = false;
    Row::new().show(ui, |ui, _| {
        picked_kind = Select::new(words.program.clone(), Bind::given(kind), &programs).id_salt("program").show(ui).value().copied();
        if models.len() > 1 {
            picked_model = Select::new(words.model.clone(), Bind::given(model.clone()), &models).id_salt("model").show(ui).value().cloned();
        }
        new_chat = Button::new(words.new_chat.clone()).enabled(!state.entries.is_empty() || state.unread.get()).show(ui).clicked();
    });
    let ask = state.permission == Permission::Ask;
    let mut toggled = None;
    Field::new(words.ask_first.clone()).id_salt("ask").layout(FieldLayout::After).show(ui, |ui, _| {
        toggled = Checkbox::new(Bind::given(ask)).show(ui).events.landed().copied();
    });
    if let Some(kind) = picked_kind.filter(|k| *k != state.connection.kind) {
        state.set_connection(Connection::new(kind, ""));
    } else if let Some(model) = picked_model.filter(|m| *m != state.connection.model) {
        let mut connection = state.connection.clone();
        connection.model = model;
        state.set_connection(connection);
    }
    if let Some(ask) = toggled.filter(|a| *a != (state.permission == Permission::Ask)) {
        state.set_permission(if ask { Permission::Ask } else { Permission::Auto });
    }
    if new_chat {
        state.new_chat();
    }
    if state.read_only {
        Notice::new(Tone::Neutral, words.read_only.clone()).layout(NoticeLayout::Inline).show(ui);
    }
}

/// The conversation, the approval cards and Working….
fn conversation(ui: &mut Ui, state: &mut AgentPanelState, words: &AgentWords) {
    program_notice(ui, state, words);
    if state.entries.is_empty() && !state.running {
        Text::new(words.empty.fill(&[("program", state.connection.kind.label())])).shade(Shade::Muted).show(ui);
    }
    let agent = state.context.agent_name();
    let last_error = state.entries.iter().rposition(|e| matches!(e, Entry::Error(_)));
    // The request the error answered, for its Try again.
    let mut retry = None;
    for (i, entry) in state.entries.iter().enumerate() {
        match entry {
            Entry::User(text) => {
                Text::new(words.you.clone()).role(TypeRole::Caption).shade(Shade::Muted).show(ui);
                SelectableText::new(words.you.clone(), text).multiline().show(ui);
            }
            Entry::Assistant(text) => {
                if !text.trim().is_empty() {
                    Text::new(Label::from(agent.clone())).role(TypeRole::Caption).shade(Shade::Muted).show(ui);
                    SelectableText::new(words.answer.clone(), text).multiline().show(ui);
                }
            }
            Entry::Tool { title, summary, state: s } => {
                let line = match s {
                    ToolState::Running => words.tool_running.fill(&[("title", title)]),
                    ToolState::Ok => words.tool_done.fill(&[("title", title)]),
                    ToolState::Failed => words.tool_failed.fill(&[("title", title)]),
                };
                let mut text = Text::new(Label::from(line)).role(TypeRole::Caption);
                if *s == ToolState::Failed {
                    text = text.tone(Tone::Bad);
                }
                text.show(ui);
                if !summary.is_empty() {
                    Text::new(Label::from(summary.clone())).role(TypeRole::Caption).shade(Shade::Faint).show(ui);
                }
            }
            Entry::Note(text) => {
                Text::new(Label::from(text.clone())).shade(Shade::Faint).show(ui);
            }
            Entry::Code { code, .. } => {
                SelectableText::new(words.code.clone(), code).multiline().mono().show(ui);
            }
            Entry::Error(text) => {
                let mut notice = Notice::new(Tone::Bad, Label::from(text.clone())).layout(NoticeLayout::Inline);
                let request = (Some(i) == last_error && !state.running).then(|| last_request(&state.entries[..i])).flatten();
                if request.is_some() {
                    notice = notice.action(NoticeAction::new(words.try_again.clone()));
                }
                if notice.show(ui).action == Some(0)
                    && let Some(request) = request
                {
                    retry = Some(request.to_string());
                }
            }
        }
    }
    let mut answered = None;
    for (i, a) in state.approvals.iter().enumerate() {
        let message = words.asks.fill(&[("tool", &a.name), ("reason", &a.reason)]);
        let mut notice = Notice::new(Tone::Warn, Label::from(message))
            .layout(NoticeLayout::Inline)
            .action(NoticeAction::new(words.allow.clone()))
            .action(NoticeAction::new(words.deny.clone()));
        if !a.detail.is_empty() {
            notice = notice.lines([Label::from(a.detail.clone())]);
        }
        match notice.show(ui).action {
            Some(0) => answered = Some((i, true)),
            Some(1) => answered = Some((i, false)),
            _ => {}
        }
    }
    if state.running {
        Row::new().show(ui, |ui, _| {
            Spinner::new().show(ui);
            Text::new(words.working.clone()).shade(Shade::Muted).show(ui);
        });
    }
    if state.thread_ended {
        Notice::new(Tone::Bad, words.thread_ended.clone()).layout(NoticeLayout::Inline).show(ui);
    }
    if let Some(error) = &state.read_failed {
        let line = words.read_failed.fill(&[("error", error)]);
        if std::mem::take(&mut state.say_read_failed) {
            announce(ui.ctx(), line.clone(), Politeness::Assertive);
        }
        Notice::new(Tone::Bad, Label::from(line)).layout(NoticeLayout::Inline).show(ui);
    }
    for line in &state.chat_file_failed {
        Notice::new(Tone::Bad, Label::from(line.clone())).layout(NoticeLayout::Inline).show(ui);
    }
    if state.usage != Usage::default() {
        let line = words.usage.fill(&[("input", &state.usage.input.to_string()), ("output", &state.usage.output.to_string())]);
        Text::new(Label::from(line)).role(TypeRole::Caption).shade(Shade::Faint).show(ui);
    }
    if let Some((i, allow)) = answered {
        state.answer(i, allow);
    }
    if let Some(text) = retry {
        state.draft = text;
    }
}

/// The transcript saved at `path` with the open file it came from, or none when there is no file. The
/// error is for a file that is there and can't be read back. A card that was saved as running is read
/// back as failed.
fn read_transcript(path: &Path) -> Result<Option<(std::fs::File, TranscriptFile)>, String> {
    let (saved, bytes) = match crate::open_and_read(path) {
        Ok(read) => read,
        Err(_) if !crate::present(path) => return Ok(None),
        Err(e) => return Err(crate::private_error(&e)),
    };
    let mut file: TranscriptFile = crate::parse_saved(&bytes)?;
    unfinished_tools_failed(&mut file.entries);
    Ok(Some((saved, file)))
}

/// Mark the tool cards still running as failed: their turn ended without finishing them.
fn unfinished_tools_failed(entries: &mut [Entry]) {
    for e in entries {
        if let Entry::Tool { state: s @ ToolState::Running, .. } = e {
            *s = ToolState::Failed;
        }
    }
}

/// What the person sent last in `entries`, for Try again.
fn last_request(entries: &[Entry]) -> Option<&str> {
    entries.iter().rev().find_map(|e| if let Entry::User(t) = e { Some(t.as_str()) } else { None })
}

/// Where the chosen program stands, when it can't run a turn now.
fn program_notice(ui: &mut Ui, state: &AgentPanelState, words: &AgentWords) {
    let kind = state.connection.kind;
    let (tone, text) = match state.statuses.get(&kind) {
        None if state.checking.is_some() => (Tone::Neutral, words.checking.as_str().to_owned()),
        Some(Status::Missing) => (Tone::Warn, words.missing.fill(&[("program", kind.label()), ("command", kind.install_command(cfg!(windows)))])),
        Some(Status::SignedOut(_)) => (Tone::Warn, words.signed_out.fill(&[("program", kind.label()), ("command", kind.login_command())])),
        Some(Status::Unsupported) => (Tone::Warn, words.unsupported.as_str().to_owned()),
        _ => return,
    };
    Notice::new(tone, Label::from(text)).layout(NoticeLayout::Inline).show(ui);
}

/// The composer and Send or Stop; whether a request was sent.
fn composer(ui: &mut Ui, state: &mut AgentPanelState, words: &AgentWords, tools: &mut dyn AgentTools) -> bool {
    let running = state.running;
    let field = TextField::new(words.message.clone(), Bind::bound(&mut state.draft))
        .placeholder(words.placeholder.clone())
        .lines(2)
        .max_lines(8)
        .wraps()
        .submits()
        .submit_key(SubmitKey::Enter)
        .sizing(Sizing::FillWidth)
        .show(ui);
    let submitted = field.submitted;
    let mut send = false;
    let mut stop = false;
    Row::new().show(ui, |ui, _| {
        if running {
            stop = Button::new(words.stop.clone()).show(ui).clicked();
        } else {
            send = Button::new(words.send.clone()).enabled(!state.draft.trim().is_empty()).show(ui).clicked();
        }
    });
    if stop {
        state.stop();
        return false;
    }
    if (send || submitted) && !running && !state.draft.trim().is_empty() {
        let text = std::mem::take(&mut state.draft);
        let context = tools.context();
        if let Err(e) = state.send(ui.ctx(), &text, context) {
            state.draft = text;
            state.entries.push(Entry::Error(e));
            return false;
        }
        return true;
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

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
        fn tool_title(&self, tool: &str, _args: &Value) -> String {
            format!("Run {tool}")
        }
    }

    fn state() -> AgentPanelState {
        AgentPanelState::new(Arc::new(App))
    }

    /// Whether a line that starts with `text` is shown under the conversation.
    fn shows(s: &AgentPanelState, text: &str) -> bool {
        s.chat_file_failed.iter().any(|line| line.starts_with(text))
    }

    #[test]
    fn a_turn_reads_as_answer_cards_and_an_end() {
        let mut s = state();
        s.entries.push(Entry::User("make it blue".into()));
        s.running = true;
        s.apply(ChatEvent::Text("On it.".into()));
        s.apply(ChatEvent::Text(" Done soon.".into()));
        s.apply(ChatEvent::ToolStart { id: "1".into(), name: "fill".into(), args: json!({}) });
        s.apply(ChatEvent::ToolEnd { id: "1".into(), name: "fill".into(), ok: true, title: String::new(), text: "filled".into() });
        s.apply(ChatEvent::ToolStart { id: "2".into(), name: "save".into(), args: json!({}) });
        s.apply(ChatEvent::Done { stopped: false });
        assert!(!s.running());
        assert_eq!(s.entries()[1], Entry::Assistant("On it. Done soon.".into()), "streamed text joins one answer");
        assert!(matches!(&s.entries()[2], Entry::Tool { title, state: ToolState::Ok, summary } if title == "Run fill" && summary == "filled"));
        assert!(matches!(&s.entries()[3], Entry::Tool { state: ToolState::Failed, .. }), "a call the turn's end cut off did not finish");
        assert!(s.say.iter().any(|(t, _)| t.contains("finished")), "the end is announced");
    }

    #[test]
    fn stop_denies_what_waits_and_an_error_is_announced() {
        let mut s = state();
        s.running = true;
        let (tx, rx) = std::sync::mpsc::channel();
        s.apply(ChatEvent::Permission {
            id: "1".into(),
            name: "save_file".into(),
            args: json!({"path": "a.png"}),
            reason: "writes a file".into(),
            reply: tx,
        });
        assert_eq!(s.waiting_approvals(), 1);
        assert!(s.say.iter().any(|(t, p)| t.contains("save_file") && *p == Politeness::Assertive), "an approval request is announced at once");
        s.stop();
        assert_eq!(rx.recv().ok(), Some(false), "a stopped turn's call is denied, not left waiting");
        assert_eq!(s.waiting_approvals(), 0);
        s.apply(ChatEvent::Error("Codex is not installed".into()));
        s.apply(ChatEvent::Done { stopped: false });
        assert!(matches!(s.entries().last(), Some(Entry::Error(_))));
        assert!(!s.say.iter().any(|(t, _)| t.contains("finished")), "a failed turn is not announced as finished");
    }

    #[test]
    fn an_allowed_call_is_answered_once_and_the_transcript_round_trips() {
        let mut s = state();
        s.running = true;
        let (tx, rx) = std::sync::mpsc::channel();
        s.apply(ChatEvent::Permission { id: "1".into(), name: "open".into(), args: json!({}), reason: "reads a file".into(), reply: tx });
        s.answer(0, true);
        s.answer(0, true);
        assert_eq!(rx.try_iter().collect::<Vec<_>>(), vec![true]);
        let dir = std::env::temp_dir().join(format!("craft-agent-panel-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        s.set_folder(Some(dir.clone()));
        s.entries.push(Entry::User("hello".into()));
        s.connection = Connection::new(CliKind::Codex, "saved-model");
        s.save();
        let mut t = state();
        #[cfg(target_os = "macos")]
        {
            let path = dir.join("transcript.json");
            crate::tests::share_file(&path);
            let flag = |flag: &str| std::process::Command::new("/usr/bin/chflags").arg(flag).arg(&path).status().expect("chflags").success();
            let mut locked = state();
            assert!(flag("uchg"));
            locked.set_folder(Some(dir.clone()));
            assert!(flag("nouchg"));
            assert_eq!(locked.entries(), s.entries());
            assert_eq!(locked.connection(), s.connection());
            // Dropping the panel would save the chat to a new file without a list.
            locked.folder = None;
            drop(locked);
            assert!(craft_owner_only::has_access_list(&path).expect("access control list"));
        }
        t.set_folder(Some(dir.clone()));
        #[cfg(target_os = "macos")]
        crate::tests::assert_private(&dir.join("transcript.json"));
        assert_eq!(t.entries(), s.entries());
        assert_eq!(t.connection(), s.connection());
        assert_ne!(t.models, state().models, "the models offered are the restored program's");
        #[cfg(target_os = "macos")]
        for text in ["{", r#"{"version":9,"entries":[{"User":"hello"}]}"#] {
            let path = dir.join("transcript.json");
            std::fs::write(&path, text).expect("write");
            crate::tests::share_file(&path);
            let mut rejected = state();
            rejected.set_folder(Some(dir.clone()));
            assert!(rejected.entries().is_empty());
            assert!(craft_owner_only::has_access_list(&path).expect("access control list"));
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_call_that_asks_after_its_turn_ended_is_denied_and_an_expired_one_goes() {
        let mut s = state();
        let (tx, rx) = std::sync::mpsc::channel();
        s.apply(ChatEvent::Permission { id: "1".into(), name: "save_file".into(), args: json!({}), reason: "writes".into(), reply: tx });
        assert_eq!(rx.try_recv().ok(), Some(false), "no turn runs: refused at once");
        assert_eq!(s.waiting_approvals(), 0);
        s.running = true;
        let (tx, _rx) = std::sync::mpsc::channel();
        s.apply(ChatEvent::Permission { id: "2".into(), name: "save_file".into(), args: json!({}), reason: "writes".into(), reply: tx });
        assert_eq!(s.waiting_approvals(), 1);
        s.apply(ChatEvent::PermissionExpired { id: "2".into() });
        assert_eq!(s.waiting_approvals(), 0, "the card of a call that stopped waiting is gone");
    }

    #[test]
    fn a_new_chat_drops_what_the_left_turn_still_reports() {
        let mut s = state();
        s.entries.push(Entry::User("old request".into()));
        s.running = true;
        s.new_chat();
        assert!(!s.running(), "a new request can be sent");
        let (tx, rx) = std::sync::mpsc::channel();
        for e in [
            ChatEvent::Text("old answer".into()),
            ChatEvent::Permission { id: "1".into(), name: "save_file".into(), args: json!({}), reason: "writes".into(), reply: tx },
            ChatEvent::Done { stopped: true },
        ] {
            s.take(e);
        }
        assert!(s.entries().is_empty(), "{:?}", s.entries());
        assert_eq!(rx.try_recv().ok(), Some(false));
        s.entries.push(Entry::User("new request".into()));
        s.running = true;
        s.take(ChatEvent::Text("new answer".into()));
        assert_eq!(s.entries().last(), Some(&Entry::Assistant("new answer".into())), "the next turn's events count again");
    }

    #[test]
    fn a_new_chat_that_cant_clear_the_saved_one_keeps_it_on_screen() {
        let mut s = state();
        // A folder path that is a file: nothing can be written in it.
        let blocked = std::env::temp_dir().join(format!("craft-agent-blocked-{}", std::process::id()));
        std::fs::write(&blocked, b"").expect("file");
        s.folder = Some(blocked.clone());
        s.entries.push(Entry::User("old request".into()));
        s.entries.push(Entry::Tool { title: "Run fill".into(), summary: String::new(), state: ToolState::Running });
        s.running = true;
        s.take(ChatEvent::Unsaved { error: "no room".into(), left: false });
        s.new_chat();
        assert_eq!(s.entries().first(), Some(&Entry::User("old request".into())), "{:?}", s.entries());
        assert!(shows(&s, "The chat could not be cleared: "), "the failure is shown");
        assert!(shows(&s, "The agent may not remember all of this chat"), "the earlier warning still applies: {:?}", s.chat_file_failed);
        // Not as a failed request: its Try again would offer the old request again.
        assert!(!s.entries().iter().any(|e| matches!(e, Entry::Error(_))), "{:?}", s.entries());
        assert!(s.running(), "the turn of the chat that stays was left");
        s.take(ChatEvent::ToolEnd { id: "1".into(), name: "fill".into(), ok: true, title: String::new(), text: "Filled".into() });
        assert!(matches!(s.entries().last(), Some(Entry::Tool { state: ToolState::Ok, .. })), "the turn's events are dropped");
        s.set_folder(None);
        assert!(shows(&s, "The last chat could not be saved: "), "{:?}", s.chat_file_failed);
        assert_eq!(s.chat_file_failed.len(), 1, "the failed New chat shows under another chat");
        let _ = std::fs::remove_file(&blocked);
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_new_chat_clears_the_program_conversation_and_usage_only_after_saving() {
        let blocked = craft_testkit::temp::TempDir::new("agent-new-chat-blocked").expect("dir");
        std::fs::create_dir_all(blocked.path().join("transcript.json").join("full")).expect("block transcript");
        let writable = craft_testkit::temp::TempDir::new("agent-new-chat-writable").expect("dir");
        let blocked_session = blocked.path().join("session.json");
        let writable_session = writable.path().join("session.json");
        let session = br#"{"version":1,"cli_kind":"claudeCode","cli_session":"s-1"}"#;
        for path in [&blocked_session, &writable_session] {
            std::fs::write(path, session).expect("write session");
            assert!(crate::session::resumes(path));
        }

        let ctx = egui::Context::default();
        let new_chat = |s: &mut AgentPanelState| {
            s.start(&ctx);
            s.new_chat();
            let worker = s.worker.as_mut().expect("worker");
            worker.commands.send(crate::Command::Shutdown).expect("send shutdown");
            worker.handle.take().expect("worker thread").join().expect("join worker thread");
        };
        let mut s = state();
        let entry = Entry::User("old request".into());
        let usage = Usage { input: 12, output: 3 };
        s.folder = Some(blocked.path().to_path_buf());
        s.entries.push(entry.clone());
        s.usage = usage;
        new_chat(&mut s);
        assert!(crate::session::resumes(&blocked_session));
        assert_eq!(s.entries(), &[entry]);
        assert_eq!(s.usage, usage);

        s.folder = Some(writable.path().to_path_buf());
        new_chat(&mut s);
        assert!(s.entries().is_empty());
        assert_eq!(s.usage, Usage::default());
        assert!(!crate::session::resumes(&writable_session));
    }

    #[test]
    fn a_chat_left_unsaved_is_named_under_the_next_one() {
        let dir = std::env::temp_dir().join(format!("craft-agent-left-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        // A folder in the transcript's place: the transcript can be neither written nor read.
        std::fs::create_dir_all(dir.join("transcript.json").join("full")).expect("dir");
        let lost = |s: &AgentPanelState| shows(s, "The last chat could not be saved: ");
        let mut s = state();
        s.set_folder(Some(dir.clone()));
        s.set_folder(None);
        assert!(s.chat_file_failed.is_empty(), "an empty chat loses nothing");
        s.set_folder(Some(dir.clone()));
        s.entries.push(Entry::User("request".into()));
        s.set_folder(None);
        assert!(s.entries().is_empty() && lost(&s), "{:?}", s.chat_file_failed);
        assert!(s.say.iter().any(|(line, p)| line.starts_with("The last chat") && *p == Politeness::Assertive), "the loss is announced");
        // The next document opens in the same pass, with a chat of its own.
        let next = dir.join("next");
        s.set_folder(Some(next.clone()));
        assert!(lost(&s), "the document closed in between hid the loss");
        s.entries.push(Entry::User("another request".into()));
        s.set_folder(None);
        assert!(s.chat_file_failed.is_empty(), "this chat was saved");
        let _ = std::fs::remove_dir_all(&dir);
    }

    const UNREAD_SESSION: &[u8] = br#"{"version":1,"cli_kind":"claudeCode","cli_session":"s-1"}"#;

    /// A folder whose saved chat is `transcript` and which holds the program's conversation of that chat.
    fn folder_with(transcript: &[u8]) -> craft_testkit::temp::TempDir {
        let dir = craft_testkit::temp::TempDir::new("agent-unread").expect("dir");
        std::fs::write(dir.path().join("transcript.json"), transcript).expect("transcript");
        std::fs::write(dir.path().join("session.json"), UNREAD_SESSION).expect("session");
        dir
    }

    /// A saved chat of an earlier version, which has no id.
    #[cfg(not(target_arch = "wasm32"))]
    fn readable_transcript() -> Vec<u8> {
        transcript_of(None)
    }

    /// A saved chat with the id `chat`.
    #[cfg(not(target_arch = "wasm32"))]
    fn transcript_of(chat: Option<u64>) -> Vec<u8> {
        let file = TranscriptFile { version: 1, entries: vec![Entry::User("old request".into())], connection: Connection::default(), chat };
        serde_json::to_vec(&file).expect("encode transcript")
    }

    /// The program's conversation saved with the chat 7.
    #[cfg(not(target_arch = "wasm32"))]
    const SESSION_OF_7: &[u8] = br#"{"version":1,"cli_kind":"claudeCode","cli_session":"s-1","chat":7}"#;

    /// Send a request whose turn is stopped before it begins, so no program starts.
    #[cfg(not(target_arch = "wasm32"))]
    fn stopped_turn(s: &mut AgentPanelState) {
        let cancel = Arc::new(std::sync::atomic::AtomicBool::new(true));
        let turn = crate::Command::Turn { text: "hi".into(), context: None, images: Vec::new(), read_only: false, cancel };
        assert!(s.worker.as_ref().expect("worker").commands.send(turn).is_ok());
        s.entries.push(Entry::User("hi".into()));
        s.running = true;
    }

    /// Take in what the agent thread reports, up to the end of its turn.
    #[cfg(not(target_arch = "wasm32"))]
    fn take_turn(s: &mut AgentPanelState) {
        while s.running() {
            let event = s.worker.as_ref().expect("worker").events.recv().expect("the worker runs");
            s.take(event);
        }
    }

    /// Open the chat in `dir` with an agent thread: whether its conversation is reported as unread.
    #[cfg(not(target_arch = "wasm32"))]
    fn opens_unread(dir: &Path) -> bool {
        let mut s = state();
        s.set_folder(Some(dir.to_path_buf()));
        assert!(!s.entries().is_empty(), "a chat to resume");
        s.start(&egui::Context::default());
        finish_worker(&mut s);
        let unread = s.worker.as_ref().expect("worker").events.try_iter().filter(|e| matches!(e, ChatEvent::Unread { .. })).count();
        assert!(unread <= 1);
        unread == 1
    }

    /// A folder with the saved chat `transcript` and a folder in the place of the program's conversation,
    /// which can't be read or renamed.
    #[cfg(not(target_arch = "wasm32"))]
    fn folder_with_blocked_session(transcript: &[u8]) -> craft_testkit::temp::TempDir {
        let dir = folder_with(transcript);
        let session = dir.path().join("session.json");
        std::fs::remove_file(&session).expect("remove");
        std::fs::create_dir(&session).expect("dir");
        dir
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_new_chat_keeps_the_chat_whose_conversation_is_unread_after_a_turn_or_not_yet_reported() {
        for (text, turn) in [(&b"{"[..], true), (&readable_transcript()[..], true), (&readable_transcript()[..], false)] {
            let dir = folder_with_blocked_session(text);
            let case = format!("{}, turn: {turn}", String::from_utf8_lossy(text));
            let mut s = state();
            s.set_folder(Some(dir.path().to_path_buf()));
            s.start(&egui::Context::default());
            if turn {
                stopped_turn(&mut s);
                take_turn(&mut s);
            }
            let saved = std::fs::read(dir.path().join("transcript.json")).expect("transcript");
            let entries = s.entries().to_vec();
            assert!(!entries.is_empty(), "{case}");
            // What the agent thread says of the conversation is not taken in without a turn.
            s.new_chat();
            assert_eq!(s.entries(), entries, "{case}: the chat was cleared");
            assert!(shows(&s, "The chat could not be cleared: "), "{case}: {:?}", s.chat_file_failed);
            assert_eq!(std::fs::read(dir.path().join("transcript.json")).expect("transcript"), saved, "{case}");
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_conversation_that_a_turn_cant_rename_is_kept_and_not_resumed() {
        for text in [&b"{"[..], &readable_transcript()[..]] {
            for left in [false, true] {
                let case = format!("{}, left: {left}", String::from_utf8_lossy(text));
                let dir = folder_with_blocked_session(text);
                let session = dir.path().join("session.json");
                let mut s = state();
                s.set_folder(Some(dir.path().to_path_buf()));
                s.start(&egui::Context::default());
                stopped_turn(&mut s);
                if left {
                    s.set_folder(None);
                } else {
                    take_turn(&mut s);
                }
                finish_worker(&mut s);
                drop(s);

                // The older conversation can be read again.
                std::fs::remove_dir(&session).expect("remove");
                std::fs::write(&session, UNREAD_SESSION).expect("session");
                assert!(opens_unread(dir.path()), "{case}: the older conversation is resumed");
                assert_eq!(std::fs::read(&session).expect("kept"), UNREAD_SESSION, "{case}");

                // The next turn renames it, and what it saves is the chat's own.
                let mut s = state();
                s.set_folder(Some(dir.path().to_path_buf()));
                s.start(&egui::Context::default());
                stopped_turn(&mut s);
                take_turn(&mut s);
                finish_worker(&mut s);
                drop(s);
                assert_eq!(std::fs::read(dir.path().join("session.unread-1.json")).expect("renamed"), UNREAD_SESSION, "{case}");
                assert!(!opens_unread(dir.path()), "{case}: the chat's own conversation is not resumed");
            }
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_new_chat_renames_nothing_more_when_the_turns_end_is_still_to_be_taken_in() {
        for (text, reported) in [(&b"{"[..], false), (&readable_transcript()[..], false), (&readable_transcript()[..], true)] {
            let case = format!("{}, reported: {reported}", String::from_utf8_lossy(text));
            let dir = folder_with(text);
            std::fs::write(dir.path().join("session.json"), b"{").expect("session");
            let mut s = state();
            s.set_folder(Some(dir.path().to_path_buf()));
            s.start(&egui::Context::default());
            stopped_turn(&mut s);
            finish_worker(&mut s);
            if reported {
                let event = s.worker.as_ref().expect("worker").events.recv().expect("an event");
                assert!(matches!(event, ChatEvent::Unread { .. }), "{case}");
                s.take(event);
            }
            s.new_chat();
            assert!(s.entries().is_empty(), "{case}: {:?}", s.chat_file_failed);
            assert_eq!(std::fs::read(dir.path().join("session.unread-1.json")).expect("renamed"), b"{", "{case}");
            assert!(!dir.path().join("session.unread-2.json").exists(), "{case}: the turn's own conversation was set aside");
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_chat_whose_conversation_was_read_keeps_its_id_when_it_cant_be_read_later() {
        for chat in [None, Some(7)] {
            for (read, answer) in [(false, false), (true, false), (true, true)] {
                let case = format!("chat: {chat:?}, read: {read}, answer: {answer}");
                let dir = folder_with(&transcript_of(chat));
                let (transcript, session) = (dir.path().join("transcript.json"), dir.path().join("session.json"));
                std::fs::write(&session, SESSION_OF_7).expect("session");
                let mut s = state();
                s.set_folder(Some(dir.path().to_path_buf()));
                if read {
                    s.start(&egui::Context::default());
                    finish_worker(&mut s);
                }
                s.running = true;
                if answer {
                    s.take(ChatEvent::Text("answer".into()));
                }
                std::fs::remove_file(&session).expect("remove");
                std::fs::create_dir(&session).expect("dir");
                s.set_folder(None);
                let (_, file) = read_transcript(&transcript).expect("read").expect("transcript");
                assert_eq!(file.chat == chat, read, "{case}: saved as {:?}", file.chat);
            }
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_card_that_expires_late_does_not_part_an_unread_chat_from_its_new_conversation() {
        let dir = folder_with(&transcript_of(Some(7)));
        let session = dir.path().join("session.json");
        std::fs::write(&session, b"{").expect("session");
        let mut s = state();
        s.set_folder(Some(dir.path().to_path_buf()));
        s.start(&egui::Context::default());
        // Of a turn that ended before this chat was opened.
        s.take(ChatEvent::PermissionExpired { id: "1".into() });
        stopped_turn(&mut s);
        take_turn(&mut s);
        finish_worker(&mut s);
        let id = s.chat.expect("an id");
        assert_ne!(id, 7, "the unread conversation could be resumed");
        assert!(crate::session::belongs(&session, Some(id)), "the turn's conversation has another id");
        drop(s);
        assert!(!opens_unread(dir.path()), "the turn's conversation is not resumed");
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn the_agent_thread_goes_by_the_id_of_a_chat_left_before_its_conversation_was_read() {
        // The file changed after the panel looked at it: it can be read after all, or not any more.
        for (saved, id, resumes) in [(SESSION_OF_7, 8, true), (&b"{"[..], 7, false)] {
            let dir = folder_with(b"{");
            let session = dir.path().join("session.json");
            std::fs::write(&session, saved).expect("session");
            let mut s = state();
            s.start(&egui::Context::default());
            let resumed_as = Arc::new(std::sync::OnceLock::from(Some(id)));
            let start = crate::Start::Resume { chat: Some(7), otherwise: Some(8), resumed_as };
            s.worker.as_ref().expect("worker").start_history(Some(session.clone()), start).expect("sent");
            stopped_turn(&mut s);
            finish_worker(&mut s);
            assert!(crate::session::belongs(&session, Some(id)), "the conversation is not saved as {id}");
            assert_eq!(crate::session::resumes(&session), resumes, "{id}");
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_chat_keeps_its_conversation_when_only_the_transcript_cant_be_cleared() {
        let dir = folder_with(&readable_transcript());
        let (transcript, session) = (dir.path().join("transcript.json"), dir.path().join("session.json"));
        std::fs::write(&session, b"{").expect("session");
        let mut s = state();
        s.set_folder(Some(dir.path().to_path_buf()));
        // A chat with an id: one without takes the conversation of any.
        s.chat = Some(7);
        s.start(&egui::Context::default());
        let event = s.worker.as_ref().expect("worker").events.recv().expect("the worker runs");
        s.take(event);
        assert!(s.session_unread);
        std::fs::remove_file(&transcript).expect("remove");
        std::fs::create_dir(&transcript).expect("dir");
        s.new_chat();
        assert_eq!(s.entries(), [Entry::User("old request".into())]);
        assert_eq!(std::fs::read(dir.path().join("session.unread-1.json")).expect("renamed"), b"{");

        // The chat goes on, and its next turn is saved in both files under one id.
        std::fs::remove_dir(&transcript).expect("remove");
        stopped_turn(&mut s);
        take_turn(&mut s);
        assert!(!opens_unread(dir.path()), "the turn's conversation is not resumed");
        s.new_chat();
        stopped_turn(&mut s);
        take_turn(&mut s);
        assert!(!opens_unread(dir.path()), "the new chat's conversation is not resumed");
        assert!(!dir.path().join("session.unread-2.json").exists());
    }

    /// End the agent thread once it has done what it was told.
    #[cfg(not(target_arch = "wasm32"))]
    fn finish_worker(s: &mut AgentPanelState) {
        let worker = s.worker.as_mut().expect("worker");
        worker.commands.send(crate::Command::Shutdown).expect("send shutdown");
        worker.handle.take().expect("worker thread").join().expect("join worker thread");
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_saved_chat_that_cant_be_read_is_kept_until_there_is_one_to_save() {
        for (text, why) in
            [(&b"{"[..], "the file is damaged"), (br#"{"version":9,"entries":7}"#, "another version"), (br#"{"version":1,"entries":7}"#, "damaged")]
        {
            let dir = folder_with(text);
            let read = |name: &str| std::fs::read(dir.path().join(name)).ok();
            let mut s = state();
            s.start(&egui::Context::default());
            s.set_folder(Some(dir.path().to_path_buf()));
            assert!(s.read_failed.as_ref().is_some_and(|e| e.contains(why)), "{why}: {:?}", s.read_failed);
            s.save();
            s.set_folder(None);
            assert_eq!(s.read_failed, None, "the next chat has nothing to do with it");
            finish_worker(&mut s);
            s.set_folder(Some(dir.path().to_path_buf()));
            drop(s);
            assert_eq!(read("transcript.json").as_deref(), Some(text), "{why}: an untouched empty chat was saved over it");
            assert_eq!(read("session.json").as_deref(), Some(UNREAD_SESSION), "{why}: its conversation was cleared");

            let mut s = state();
            s.set_folder(Some(dir.path().to_path_buf()));
            s.entries.push(Entry::User("request".into()));
            s.running = true;
            s.apply(ChatEvent::Done { stopped: false });
            assert_eq!(read("transcript.unread-1.json").as_deref(), Some(text), "{why}");
            let saved = s.entries().to_vec();
            s.set_folder(None);
            s.set_folder(Some(dir.path().to_path_buf()));
            assert_eq!((s.entries(), &s.read_failed), (&saved[..], &None), "{why}: the new chat is saved in its place");
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_new_chat_renames_both_files_of_a_chat_that_cant_be_read() {
        for worker in [false, true] {
            let dir = folder_with(b"{");
            let read = |name: &str| std::fs::read(dir.path().join(name)).ok();
            let mut s = state();
            s.set_folder(Some(dir.path().to_path_buf()));
            if worker {
                s.start(&egui::Context::default());
            }
            s.new_chat();
            if worker {
                finish_worker(&mut s);
            }
            assert_eq!((&s.read_failed, s.chat_file_failed.len()), (&None, 0));
            assert_eq!(read("transcript.unread-1.json").as_deref(), Some(&b"{"[..]), "worker: {worker}");
            assert_eq!(read("session.unread-1.json").as_deref(), Some(UNREAD_SESSION), "worker: {worker}");
            s.set_folder(None);
            s.set_folder(Some(dir.path().to_path_buf()));
            assert_eq!(s.read_failed, None, "worker: {worker}: the new chat was saved");
        }
    }

    #[test]
    fn a_new_chat_that_cant_rename_the_transcript_leaves_the_conversation_too() {
        let dir = craft_testkit::temp::TempDir::new("agent-unread-stays").expect("dir");
        // A folder in the transcript's place can't be read or renamed.
        std::fs::create_dir(dir.path().join("transcript.json")).expect("dir");
        std::fs::write(dir.path().join("session.json"), UNREAD_SESSION).expect("session");
        let mut s = state();
        s.set_folder(Some(dir.path().to_path_buf()));
        assert!(s.read_failed.is_some());
        s.new_chat();
        assert!(shows(&s, "The chat could not be cleared: "), "{:?}", s.chat_file_failed);
        assert_eq!(std::fs::read(dir.path().join("session.json")).expect("kept"), UNREAD_SESSION);
        assert!(!dir.path().join("session.unread-1.json").exists());
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_new_chat_that_cant_rename_the_conversation_leaves_the_transcript_too() {
        let readable = readable_transcript();
        // Without a worker only a chat that could not be read has a conversation known as unread.
        for (text, worker) in [(&b"{"[..], false), (&b"{"[..], true), (&readable[..], true)] {
            let dir = folder_with(text);
            let read = |name: &str| std::fs::read(dir.path().join(name)).ok();
            let session = dir.path().join("session.json");
            // A folder in the conversation's place can't be read or renamed.
            std::fs::remove_file(&session).expect("remove");
            std::fs::create_dir(&session).expect("dir");
            let mut s = state();
            s.set_folder(Some(dir.path().to_path_buf()));
            let (entries, read_failed) = (s.entries().to_vec(), s.read_failed.clone());
            if worker {
                s.start(&egui::Context::default());
                finish_worker(&mut s);
                // The thread has ended, but the panel still counts it as running.
                let w = s.worker.as_ref().expect("worker");
                w.alive.store(true, std::sync::atomic::Ordering::Relaxed);
                let reported: Vec<ChatEvent> = w.events.try_iter().collect();
                assert_eq!(reported.len(), usize::from(read_failed.is_none()), "only a conversation to resume is reported");
                for event in reported {
                    s.take(event);
                }
            }
            s.new_chat();
            assert!(shows(&s, "The chat could not be cleared: "), "worker: {worker}: {:?}", s.chat_file_failed);
            assert_eq!((s.entries(), &s.read_failed), (&entries[..], &read_failed), "worker: {worker}");
            assert_eq!(read("transcript.json").as_deref(), Some(text), "worker: {worker}: the chat was replaced");
            assert!(!dir.path().join("transcript.unread-1.json").exists(), "worker: {worker}");

            // Once it can be renamed, New chat goes on.
            std::fs::remove_dir(&session).expect("remove");
            std::fs::write(&session, UNREAD_SESSION).expect("session");
            s.new_chat();
            assert!(s.entries().is_empty() && s.read_failed.is_none() && s.chat_file_failed.is_empty(), "worker: {worker}");
            assert_eq!(read("session.unread-1.json").as_deref(), Some(UNREAD_SESSION), "worker: {worker}");
            let aside = read_failed.is_some().then_some(text);
            assert_eq!(read("transcript.unread-1.json").as_deref(), aside, "worker: {worker}");
        }
    }

    /// The agent thread saves the chat's turn between the look at the file and its rename. The saved turn keeps its name,
    /// and one saved after the rename is not replaced by it.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_conversation_saved_while_the_unread_one_is_renamed_keeps_its_name() {
        for saves_again in [false, true] {
            let dir = craft_testkit::temp::TempDir::new("agent-aside-race").expect("dir");
            let (session, aside) = (dir.path().join("session.json"), dir.path().join("session.unread-1.json"));
            std::fs::write(&session, b"{").expect("session");
            let own = |file: &Path| {
                if file == session {
                    std::fs::write(&session, b"turn").expect("the turn");
                    return false;
                }
                if saves_again {
                    std::fs::write(&session, b"next turn").expect("the next turn");
                }
                std::fs::read(file).expect("the renamed file") == b"turn"
            };
            assert_eq!(set_aside_unless(&session, own), Ok(()));
            let expected: (&[u8], Option<&[u8]>) = if saves_again { (b"next turn", Some(b"turn")) } else { (b"turn", None) };
            assert_eq!(std::fs::read(&session).expect("session"), expected.0, "saves again: {saves_again}");
            assert_eq!(std::fs::read(&aside).ok().as_deref(), expected.1, "saves again: {saves_again}");
        }
    }

    /// A volume whose only rename that keeps an existing file is an empty new file and a rename over it. It says when it
    /// is between the two, and whether the agent thread could save then.
    #[cfg(not(target_arch = "wasm32"))]
    struct TwoSteps {
        between: Sender<()>,
        saves_wait: std::cell::Cell<Option<bool>>,
    }

    #[cfg(not(target_arch = "wasm32"))]
    impl craft_atomic::AtomicFs for TwoSteps {
        fn create_new(&self, path: &Path, permissions: craft_atomic::NewFilePermissions) -> std::io::Result<std::fs::File> {
            craft_atomic::RealFs.create_new(path, permissions)
        }
        fn sync(&self, file: &std::fs::File) -> std::io::Result<()> {
            craft_atomic::RealFs.sync(file)
        }
        fn rename(&self, from: &Path, to: &Path) -> std::io::Result<()> {
            self.saves_wait.set(Some(crate::session::saves_are_held()));
            let _ = self.between.send(());
            craft_atomic::RealFs.rename(from, to)
        }
        fn hard_link(&self, _from: &Path, _to: &Path) -> std::io::Result<()> {
            Err(std::io::ErrorKind::Unsupported.into())
        }
        fn remove(&self, path: &Path) -> std::io::Result<()> {
            craft_atomic::RealFs.remove(path)
        }
        fn sync_dir(&self, dir: &Path) -> std::io::Result<()> {
            craft_atomic::RealFs.sync_dir(dir)
        }
        fn set_permissions(&self, file: &std::fs::File, perms: std::fs::Permissions) -> std::io::Result<()> {
            craft_atomic::RealFs.set_permissions(file, perms)
        }
        #[cfg(unix)]
        fn set_group(&self, file: &std::fs::File, gid: u32) -> std::io::Result<()> {
            craft_atomic::RealFs.set_group(file, gid)
        }
    }

    /// The agent thread saves the next turn while the renamed conversation gets its name back in two steps. The save
    /// waits, so the newer conversation is the one that stays.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_conversation_saved_while_the_older_one_gets_its_name_back_is_kept() {
        let dir = craft_testkit::temp::TempDir::new("agent-put-back-race").expect("dir");
        let (session, aside) = (dir.path().join("session.json"), dir.path().join("session.unread-1.json"));
        std::fs::write(&aside, UNREAD_SESSION).expect("the renamed conversation");
        let (_bridge, remote) = bridge::pair(Arc::new(|| {}));
        let mut agent = crate::session::Agent::new(Connection::new(CliKind::ClaudeCode, ""), Arc::new(App), remote);
        agent.set_usage(Usage { input: 7, output: 9 });
        let (between, wait) = std::sync::mpsc::channel();
        let fs = TwoSteps { between, saves_wait: std::cell::Cell::new(None) };
        std::thread::scope(|threads| {
            let saved = threads.spawn(|| {
                let (agent, wait) = (agent, wait);
                wait.recv().expect("between the steps");
                let saved = agent.save_history(&session);
                (saved, agent.is_saved_in(&session))
            });
            assert_eq!(put_back_with(&fs, &aside, &session), Ok(()));
            assert_eq!(saved.join().expect("the agent thread"), (Ok(()), true));
        });
        assert_eq!(fs.saves_wait.get(), Some(true), "a save waits between the two steps");
        assert!(!aside.exists(), "the older conversation was put back before the save");
    }

    /// The panel on a saved chat that can't be read, while a turn of a new request in it runs. What the
    /// agent thread reports is sent through the channel.
    #[cfg(not(target_arch = "wasm32"))]
    fn turn_over_an_unread_chat(dir: &Path) -> (AgentPanelState, Sender<ChatEvent>) {
        let mut s = state();
        s.set_folder(Some(dir.to_path_buf()));
        assert!(s.read_failed.is_some());
        s.start(&egui::Context::default());
        let (tx, rx) = std::sync::mpsc::channel();
        s.worker.as_mut().expect("worker").events = rx;
        s.entries.push(Entry::User("request".into()));
        s.running = true;
        (s, tx)
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn an_unread_chat_left_during_a_turn_is_kept_beside_the_new_one() {
        for ended in [false, true] {
            for closed in [false, true] {
                let case = format!("ended: {ended}, closed: {closed}");
                let dir = folder_with(b"{");
                let (mut s, tx) = turn_over_an_unread_chat(dir.path());
                tx.send(ChatEvent::Text("answer".into())).expect("queue");
                if ended {
                    tx.send(ChatEvent::Done { stopped: false }).expect("queue");
                }
                if closed {
                    drop(s);
                } else {
                    s.set_folder(None);
                    assert_eq!((s.discarding, s.running()), (usize::from(!ended), false), "{case}");
                    assert!(s.entries().is_empty() && s.chat_file_failed.is_empty(), "{case}: {:?}", s.chat_file_failed);
                }
                let read = |name: &str| std::fs::read(dir.path().join(name)).ok();
                assert_eq!(read("transcript.unread-1.json").as_deref(), Some(&b"{"[..]), "{case}: the unread chat is lost");
                assert!(!dir.path().join("transcript.unread-2.json").exists(), "{case}: the new chat was set aside too");
                let (_, file) = read_transcript(&dir.path().join("transcript.json")).expect("read").expect("transcript");
                assert_eq!(file.entries, [Entry::User("request".into()), Entry::Assistant("answer".into())], "{case}");
            }
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_new_chat_during_a_turn_over_an_unread_chat_keeps_its_files_and_drops_the_turn() {
        let dir = folder_with(b"{");
        let read = |name: &str| std::fs::read(dir.path().join(name)).ok();
        let (mut s, _events) = turn_over_an_unread_chat(dir.path());
        s.new_chat();
        assert_eq!((s.discarding, s.running(), &s.read_failed), (1, false, &None));
        assert_eq!(read("transcript.unread-1.json").as_deref(), Some(&b"{"[..]));
        assert_eq!(read("session.unread-1.json").as_deref(), Some(UNREAD_SESSION));
        s.take(ChatEvent::Text("late answer".into()));
        s.take(ChatEvent::Done { stopped: true });
        finish_worker(&mut s);
        drop(s);
        let (_, file) = read_transcript(&dir.path().join("transcript.json")).expect("read").expect("transcript");
        assert!(file.entries.is_empty(), "{:?}", file.entries);
        assert!(!crate::session::resumes(&dir.path().join("session.json")), "the new chat resumes the old conversation");
        assert!(!dir.path().join("session.unread-2.json").exists());
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_new_chat_after_a_turn_over_an_unread_chat_renames_nothing_more() {
        let dir = folder_with(b"{");
        let (mut s, _events) = turn_over_an_unread_chat(dir.path());
        finish_worker(&mut s);
        // The agent thread sets the unread conversation aside before it reports the turn's end.
        let session = dir.path().join("session.json");
        std::fs::rename(&session, dir.path().join("session.unread-1.json")).expect("rename");
        let id = s.chat.expect("the new chat's id");
        std::fs::write(&session, format!(r#"{{"version":1,"cli_kind":"claudeCode","cli_session":"s-2","chat":{id}}}"#))
            .expect("the turn's conversation");
        s.take(ChatEvent::Done { stopped: false });
        s.new_chat();
        assert!(s.entries().is_empty());
        assert!(dir.path().join("transcript.unread-1.json").exists());
        for name in ["transcript.unread-2.json", "session.unread-2.json"] {
            assert!(!dir.path().join(name).exists(), "{name}: a file of the chat that was read was set aside");
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn an_unread_conversation_reported_as_its_chat_is_left_is_not_named_under_the_next() {
        let dir = craft_testkit::temp::TempDir::new("agent-unread-queued").expect("dir");
        let mut s = state();
        s.set_folder(Some(dir.path().to_path_buf()));
        s.entries.push(Entry::User("request".into()));
        s.start(&egui::Context::default());
        let (tx, rx) = std::sync::mpsc::channel();
        s.worker.as_mut().expect("worker").events = rx;
        tx.send(ChatEvent::Unread { path: dir.path().join("session.json"), error: "damaged".into() }).expect("queue");
        s.set_folder(Some(dir.path().join("next")));
        assert!(s.chat_file_failed.is_empty() && s.say.is_empty(), "{:?}", s.chat_file_failed);
        assert!(!s.session_unread, "the next chat's conversation would be renamed");
    }

    #[test]
    fn a_saved_chat_that_cant_be_read_is_said_once_when_the_panel_is_shown() {
        use std::cell::RefCell;
        use std::rc::Rc;
        let dir = folder_with(b"{");
        let mut s = state();
        s.statuses = CliKind::ALL.iter().map(|k| (*k, Status::Ready(PathBuf::from(k.program())))).collect();
        s.set_folder(Some(dir.path().to_path_buf()));
        assert!(s.say_read_failed, "the panel has not been shown yet");
        let line = AgentWords::default().read_failed.fill(&[("error", s.read_failed.as_ref().expect("error"))]);
        let shared = Rc::new(RefCell::new(s));
        let panel = shared.clone();
        let mut fixture = craft_ui::testing::Fixture::new(move |ui| {
            let _ = AgentPanel::new(&mut panel.borrow_mut()).show(ui, &mut NoTools);
        });
        fixture.room(egui::vec2(420.0, 900.0)).settle();
        assert!(fixture.by_label(&line).is_some(), "{line}");
        assert!(!shared.borrow().say_read_failed);
        let new_chat = fixture.by_label("New chat").expect("New chat");
        fixture.click(&new_chat).settle();
        assert!(dir.path().join("transcript.unread-1.json").exists(), "New chat is offered for it");
        assert!(fixture.by_label(&line).is_none(), "{line}");
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn an_empty_chat_keeps_a_program_conversation_that_cant_be_read() {
        let dir = craft_testkit::temp::TempDir::new("agent-empty-unread").expect("dir");
        let session = dir.path().join("session.json");
        std::fs::write(&session, b"{").expect("session");
        let mut s = state();
        s.start(&egui::Context::default());
        s.set_folder(Some(dir.path().to_path_buf()));
        finish_worker(&mut s);
        let aside = dir.path().join("session.unread-1.json");
        assert_eq!(std::fs::read(&session).expect("kept"), b"{", "opening the chat replaced it");
        assert!(!aside.exists(), "opening the chat renamed it");
        s.new_chat();
        assert_eq!(std::fs::read(&aside).expect("renamed"), b"{");
        // One that can be read is cleared: an empty chat resumes nothing.
        std::fs::write(&session, UNREAD_SESSION).expect("session");
        s.start(&egui::Context::default());
        finish_worker(&mut s);
        assert!(!crate::session::resumes(&session));
        assert!(!dir.path().join("session.unread-2.json").exists());
    }

    #[test]
    fn a_conversation_that_cant_be_read_is_named_under_its_own_chat_only() {
        let dir = craft_testkit::temp::TempDir::new("agent-memory-unread").expect("dir");
        let named = |s: &AgentPanelState| shows(s, "The agent does not remember this chat: damaged");
        let mut s = state();
        s.set_folder(Some(dir.path().to_path_buf()));
        s.entries.push(Entry::User("request".into()));
        s.set_folder(None);
        s.set_folder(Some(dir.path().to_path_buf()));
        let unread = |name: &str| ChatEvent::Unread { path: dir.path().join(name), error: "damaged".into() };
        s.take(unread("another.json"));
        assert!(!named(&s), "of a chat the person left");
        s.take(unread("session.json"));
        assert!(named(&s), "{:?}", s.chat_file_failed);
        s.new_chat();
        s.take(unread("session.json"));
        assert!(!named(&s), "a new chat has nothing to remember");
    }

    #[test]
    fn a_chat_too_large_to_be_read_back_is_not_saved() {
        let dir = craft_testkit::temp::TempDir::new("agent-too-large").expect("dir");
        let mut s = state();
        s.set_folder(Some(dir.path().to_path_buf()));
        s.entries.push(Entry::User("request".into()));
        s.save();
        let saved = std::fs::read(dir.path().join("transcript.json")).expect("saved");
        s.entries.push(Entry::Assistant("a".repeat(crate::MAX_READ_FILE_BYTES as usize)));
        s.set_folder(None);
        assert!(shows(&s, "The last chat could not be saved: the chat is too large"), "{:?}", s.chat_file_failed);
        assert_eq!(std::fs::read(dir.path().join("transcript.json")).expect("kept"), saved);

        // One that is there already is not read, and not replaced by the empty chat.
        let large = crate::MAX_READ_FILE_BYTES + 1;
        let path = dir.path().join("transcript.json");
        std::fs::File::create(&path).expect("file").set_len(large).expect("length");
        s.set_folder(Some(dir.path().to_path_buf()));
        assert!(s.read_failed.as_ref().is_some_and(|e| e.contains("too large")), "{:?}", s.read_failed);
        drop(s);
        assert_eq!(std::fs::metadata(&path).expect("kept").len(), large);
    }

    #[cfg(unix)]
    #[test]
    fn a_link_to_a_transcript_that_is_gone_is_kept() {
        let dir = craft_testkit::temp::TempDir::new("agent-dangling").expect("dir");
        let target = dir.path().join("away").join("transcript.json");
        std::os::unix::fs::symlink(&target, dir.path().join("transcript.json")).expect("link");
        let mut s = state();
        s.set_folder(Some(dir.path().to_path_buf()));
        assert!(s.read_failed.is_some(), "the link's target may come back");
        s.new_chat();
        assert_eq!(std::fs::read_link(dir.path().join("transcript.unread-1.json")).expect("renamed"), target);
    }

    #[test]
    fn a_saved_running_tool_is_restored_as_failed() {
        let dir = craft_testkit::temp::TempDir::new("agent-running-tool").expect("dir");
        let mut s = state();
        let file = TranscriptFile {
            version: 1,
            entries: vec![Entry::Tool { title: "Run fill".into(), summary: String::new(), state: ToolState::Running }],
            connection: s.connection.clone(),
            chat: None,
        };
        let bytes = serde_json::to_vec(&file).expect("encode transcript");
        std::fs::write(dir.path().join("transcript.json"), bytes).expect("write transcript");

        s.set_folder(Some(dir.path().to_path_buf()));
        assert!(matches!(s.entries(), [Entry::Tool { state: ToolState::Failed, .. }]));
        assert!(s.transcript_is_saved());
    }

    #[cfg(unix)]
    #[test]
    fn an_unchanged_chat_in_a_folder_that_cant_be_written_is_not_called_lost() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = std::env::temp_dir().join(format!("craft-agent-readonly-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut s = state();
        s.set_folder(Some(dir.clone()));
        s.entries.push(Entry::User("request".into()));
        s.save();
        let mode = |mode| std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(mode)).expect("mode");
        mode(0o500);
        // Root writes there all the same, and then nothing fails.
        let can_write = std::fs::write(dir.join("probe"), b"").is_ok();
        s.set_folder(None);
        let unchanged = s.chat_file_failed.clone();
        s.set_folder(Some(dir.clone()));
        s.set_connection(Connection::new(s.connection.kind, "another-model"));
        s.set_folder(None);
        let model = shows(&s, "The last chat could not be saved: ");
        s.set_folder(Some(dir.clone()));
        s.entries.push(Entry::User("another request".into()));
        s.set_folder(None);
        mode(0o700);
        assert!(unchanged.is_empty(), "the saved chat is whole: {unchanged:?}");
        assert!(can_write || model, "the model picked for it is lost");
        assert!(can_write || shows(&s, "The last chat could not be saved: "), "the request after it is lost");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_program_conversation_that_cant_be_saved_is_named() {
        let error = || "no room".to_string();
        let mut s = state();
        s.entries.push(Entry::User("request".into()));
        s.running = true;
        s.take(ChatEvent::Unsaved { error: error(), left: false });
        s.take(ChatEvent::Done { stopped: false });
        assert!(shows(&s, "The agent may not remember all of this chat when it is opened again: no room"), "{:?}", s.chat_file_failed);
        // Left while a turn runs: that turn's own events are dropped, but not what the move says.
        s.running = true;
        s.set_folder(None);
        s.take(ChatEvent::Unsaved { error: error(), left: false });
        assert!(s.chat_file_failed.is_empty(), "an event of the left turn counts for the next chat");
        s.show_file_error("the transcript is lost".into());
        s.take(ChatEvent::Unsaved { error: error(), left: true });
        s.take(ChatEvent::Unsaved { error: error(), left: true });
        assert_eq!(
            s.chat_file_failed,
            ["the transcript is lost", "The agent may not remember all of an earlier chat when it is opened again: no room"],
            "both losses are shown, each once"
        );
    }

    #[test]
    fn a_chat_left_while_a_tool_runs_is_saved_with_the_tool_as_failed() {
        let dir = std::env::temp_dir().join(format!("craft-agent-left-tool-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("transcript.json");
        let running = |s: &mut AgentPanelState| {
            s.entries = vec![Entry::Tool { title: "Run fill".into(), summary: String::new(), state: ToolState::Running }];
            s.running = true;
        };
        let read_back = || {
            let bytes = std::fs::read(&path).expect("read transcript");
            let file: TranscriptFile = serde_json::from_slice(&bytes).expect("parse transcript");
            matches!(file.entries.as_slice(), [Entry::Tool { state: ToolState::Failed, .. }])
        };
        let mut s = state();
        s.set_folder(Some(dir.clone()));
        running(&mut s);
        s.set_folder(None);
        assert!(read_back(), "another document");
        std::fs::remove_file(&path).expect("remove the first transcript");
        s.set_folder(Some(dir.clone()));
        running(&mut s);
        drop(s);
        assert!(read_back(), "the window closed");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_chat_is_left_with_what_its_turn_had_already_reported() {
        let dir = craft_testkit::temp::TempDir::new("agent-left-queued").expect("dir");
        let ctx = egui::Context::default();
        let left = || {
            let mut s = state();
            s.set_folder(Some(dir.path().to_path_buf()));
            s.entries = vec![Entry::Tool { title: "Run fill".into(), summary: String::new(), state: ToolState::Running }];
            s.running = true;
            s.start(&ctx);
            let (tx, rx) = std::sync::mpsc::channel();
            s.worker.as_mut().expect("worker").events = rx;
            for e in [
                ChatEvent::Unsaved { error: "no room".into(), left: true },
                ChatEvent::ToolEnd { id: "1".into(), name: "fill".into(), ok: true, title: String::new(), text: "Filled".into() },
                ChatEvent::Shown(Shown::App(json!({}))),
                ChatEvent::Error("offline".into()),
                ChatEvent::Unsaved { error: "no room".into(), left: false },
                ChatEvent::Done { stopped: false },
            ] {
                tx.send(e).expect("queue");
            }
            s
        };
        let saved = || {
            let (_, file) = read_transcript(&dir.path().join("transcript.json")).expect("read").expect("transcript");
            file.entries
        };
        let whole = [Entry::Tool { title: "Run fill".into(), summary: "Filled".into(), state: ToolState::Ok }, Entry::Error("offline".into())];

        let mut s = left();
        s.set_folder(None);
        assert_eq!(saved(), whole, "another document");
        let earlier = "The agent may not remember all of an earlier chat when it is opened again: no room";
        assert_eq!(s.chat_file_failed, [earlier], "only the line about an earlier chat stays");
        assert_eq!(s.say.len(), 1, "the chat left is announced: {:?}", s.say.iter().map(|(t, _)| t).collect::<Vec<_>>());
        assert!(s.take_cards().is_empty(), "a card of the chat left is shown");
        assert_eq!(s.discarding, 0, "the end of the turn was already taken in");

        std::fs::remove_file(dir.path().join("transcript.json")).expect("remove the first transcript");
        drop(left());
        assert_eq!(saved(), whole, "the window closed");
    }

    #[test]
    fn a_saved_chat_of_the_greatest_size_counts_as_saved() {
        let dir = craft_testkit::temp::TempDir::new("agent-large-chat").expect("dir");
        let path = dir.path().join("transcript.json");
        let length = || std::fs::metadata(&path).expect("saved").len();
        let mut s = state();
        s.folder = Some(dir.path().to_path_buf());
        s.entries.push(Entry::User(String::new()));
        s.save();
        let text = "a".repeat((crate::MAX_READ_FILE_BYTES - length()) as usize);
        s.entries = vec![Entry::User(text)];
        s.save();
        assert_eq!(length(), crate::MAX_READ_FILE_BYTES);
        assert!(s.transcript_is_saved());
        // The panel saves as it is dropped: without the large entry that is quick.
        s.entries.clear();
    }

    #[test]
    fn a_chat_that_cant_be_saved_after_a_turn_says_so_under_the_conversation() {
        let mut s = state();
        // A folder path that is a file: nothing can be written in it.
        let blocked = std::env::temp_dir().join(format!("craft-agent-unsaved-{}", std::process::id()));
        std::fs::write(&blocked, b"").expect("file");
        s.folder = Some(blocked.clone());
        s.entries.push(Entry::User("request".into()));
        s.running = true;
        s.apply(ChatEvent::Text("answer".into()));
        s.apply(ChatEvent::Done { stopped: false });
        assert!(shows(&s, "The chat could not be saved: "), "{:?}", s.chat_file_failed);
        assert_eq!(s.entries().last(), Some(&Entry::Assistant("answer".into())), "the answer stays, without an error to try again");
        let _ = std::fs::remove_file(&blocked);
        s.folder = None;
    }

    #[test]
    fn two_left_turns_are_both_dropped_to_their_ends() {
        let mut s = state();
        s.running = true;
        s.new_chat();
        s.running = true;
        s.new_chat();
        s.entries.push(Entry::User("third request".into()));
        s.running = true;
        for e in
            [ChatEvent::Text("first".into()), ChatEvent::Done { stopped: true }, ChatEvent::Text("second".into()), ChatEvent::Done { stopped: true }]
        {
            s.take(e);
        }
        assert_eq!(s.entries(), &[Entry::User("third request".into())], "the second left turn changed the new chat");
        assert!(s.running(), "the second left turn's end ended the running one");
        s.take(ChatEvent::Text("third".into()));
        assert_eq!(s.entries().last(), Some(&Entry::Assistant("third".into())));
    }

    #[test]
    fn try_again_refills_the_request_the_error_answered() {
        use std::cell::RefCell;
        use std::rc::Rc;
        let mut s = state();
        s.statuses = CliKind::ALL.iter().map(|k| (*k, Status::Ready(PathBuf::from(k.program())))).collect();
        s.entries = vec![Entry::User("first".into()), Entry::Error("failed".into()), Entry::User("second".into()), Entry::Assistant("done".into())];
        let shared = Rc::new(RefCell::new(s));
        let panel = shared.clone();
        let mut fixture = craft_ui::testing::Fixture::new(move |ui| {
            let _ = AgentPanel::new(&mut panel.borrow_mut()).show(ui, &mut NoTools);
        });
        fixture.room(egui::vec2(420.0, 900.0)).settle();
        let again = fixture.by_label("Try again").expect("Try again");
        fixture.click(&again).settle();
        assert_eq!(shared.borrow().draft, "first");
    }

    struct NoTools;

    impl AgentTools for NoTools {
        fn tools(&mut self) -> Vec<Value> {
            Vec::new()
        }
        fn call(&mut self, _name: &str, _args: &Value, _roots: &Roots) -> crate::ToolResult {
            crate::ToolResult::error("no tools here")
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn an_ended_worker_fails_the_running_tool_card() {
        let mut s = state();
        s.entries.push(Entry::Tool { title: "Run fill".into(), summary: String::new(), state: ToolState::Running });
        s.running = true;
        let ctx = egui::Context::default();
        s.start(&ctx);
        let worker = s.worker.as_mut().expect("worker");
        worker.commands.send(crate::Command::Shutdown).expect("send shutdown");
        worker.handle.take().expect("worker thread").join().expect("join worker thread");

        s.serve(&ctx, &mut NoTools, &Roots::default());

        assert!(matches!(s.entries(), [Entry::Tool { state: ToolState::Failed, .. }]));
        assert!(!s.running());
    }

    #[test]
    fn a_taken_bridge_answers_elsewhere_until_its_agent_thread_is_gone() {
        let mut s = state();
        let ctx = egui::Context::default();
        assert!(s.take_bridge().is_none(), "no agent thread yet");
        s.start(&ctx);
        let bridge = s.take_bridge().expect("the started agent thread's bridge");
        assert!(s.take_bridge().is_none(), "taken once");
        let server = std::thread::spawn(move || {
            struct Nothing;
            impl AgentTools for Nothing {
                fn tools(&mut self) -> Vec<Value> {
                    Vec::new()
                }
                fn call(&mut self, _name: &str, _args: &Value, _roots: &Roots) -> crate::ToolResult {
                    crate::ToolResult::text("")
                }
            }
            let mut tools = Nothing;
            let roots = Roots::default();
            while bridge.serve_wait(&mut tools, &roots, std::time::Duration::from_millis(20)).is_some() {}
        });
        // The panel goes, with its agent thread: the serving thread learns it and ends.
        drop(s);
        server.join().expect("the serving thread ended");
    }

    #[test]
    fn the_panel_names_its_controls_and_a_deny_click_answers_the_agent() {
        use std::cell::RefCell;
        use std::rc::Rc;
        let mut s = state();
        // Found already: the test starts no program.
        s.statuses = CliKind::ALL.iter().map(|k| (*k, Status::Ready(PathBuf::from(k.program())))).collect();
        s.entries = vec![
            Entry::User("make the title bigger".into()),
            Entry::Assistant("Done: the title is 48 points now.".into()),
            Entry::Tool { title: "Set text size".into(), summary: "1 layer".into(), state: ToolState::Ok },
            Entry::Code { language: "json".into(), code: "{}".into() },
            Entry::Error("Codex: usage limit reached".into()),
        ];
        let (tx, rx) = std::sync::mpsc::channel();
        // A call waiting for its Allow, as a running turn leaves it.
        s.approvals.push(Approval { id: "1".into(), name: "save_file".into(), reason: "writes a file".into(), detail: "a.png".into(), reply: tx });
        let shared = Rc::new(RefCell::new(s));
        let panel = shared.clone();
        let mut fixture = craft_ui::testing::Fixture::new(move |ui| {
            let _ = AgentPanel::new(&mut panel.borrow_mut()).show(ui, &mut NoTools);
        });
        fixture.room(egui::vec2(420.0, 900.0)).settle();
        for name in ["Agent program", "New chat", "Allow", "Deny", "Message to the agent", "Send", "Try again"] {
            assert!(fixture.by_label(name).is_some(), "{name} is in the accessibility tree");
        }
        assert!(fixture.tree().is_disabled_key(fixture.by_label("Send").map(|t| t.node).expect("Send")), "nothing typed: Send is off");
        let deny = fixture.by_label("Deny").expect("Deny");
        fixture.click(&deny).settle();
        assert_eq!(rx.try_recv().ok(), Some(false), "Deny refused the call");
        assert_eq!(shared.borrow().waiting_approvals(), 0);
        assert!(fixture.by_label("Allow").is_none(), "the answered card is gone");
    }

    #[test]
    fn picking_another_model_keeps_reasoning_and_switching_program_resets_it() {
        use std::cell::RefCell;
        use std::rc::Rc;
        let mut s = state();
        s.statuses = CliKind::ALL.iter().map(|k| (*k, Status::Ready(PathBuf::from(k.program())))).collect();
        s.set_connection(Connection::new(CliKind::ClaudeCode, "sonnet").with_reasoning("high"));
        let shared = Rc::new(RefCell::new(s));
        let panel = shared.clone();
        let mut fixture = craft_ui::testing::Fixture::new(move |ui| {
            let _ = AgentPanel::new(&mut panel.borrow_mut()).show(ui, &mut NoTools);
        });
        fixture.room(egui::vec2(420.0, 900.0)).settle();

        let model_picker = fixture.by_label("Model").expect("Model picker");
        fixture.click(&model_picker).settle();
        let opus = fixture.by_label("opus").expect("opus option");
        fixture.click(&opus).settle();
        assert_eq!(shared.borrow().connection(), &Connection::new(CliKind::ClaudeCode, "opus").with_reasoning("high"));

        let program_picker = fixture.by_label("Agent program").expect("Agent program picker");
        fixture.click(&program_picker).settle();
        let codex = fixture.by_label("Codex").expect("Codex option");
        fixture.click(&codex).settle();
        assert_eq!(shared.borrow().connection(), &Connection::new(CliKind::Codex, ""));
    }

    #[test]
    fn an_empty_request_and_one_during_a_turn_are_refused() {
        let ctx = egui::Context::default();
        let mut s = state();
        assert!(s.send(&ctx, "   ", None).is_err());
        s.running = true;
        assert!(s.send(&ctx, "again", None).is_err());
        assert!(s.entries().is_empty(), "nothing was sent");
    }
}
