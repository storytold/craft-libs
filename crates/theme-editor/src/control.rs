//! ThemeCraft's control methods for agents: the method table craft-automation's control channel runs in the open
//! window, and the channel's UI-thread side (desktop only, as the channel is).
//!
//! Methods:
//! - `engine.execute {command, params}`: one command of the command layer (`craft_theme_automation::COMMANDS`), run on
//!   the window: an edit is one undo step the person sees, then saved. Answers `{"ok": true, "result": …}`, or
//!   `{"ok": false, "error": {error, next?, detail?}}` with the command layer's codes.
//! - `engine.commands`: the commands, as `command_list` lists them.
//! - `ui.inspect`: what the window shows: the shown document, the open documents and what the window adds.
//! - `ui.screenshot {path?, region?}`: a PNG of the window, inlined or written inside the write folder.
//! - `app.quit`: closes the window as its close button does.
//!
//! Commands run on one worker thread, in the order they came, against [`Window`](crate::window_host): the reply waits
//! for the command ([`Reply::AfterJob`]) and the UI thread answers the command's host calls as their steps land. A
//! frame with nothing asked reads three empty queues and changes nothing.

use std::sync::mpsc::{self, Receiver, Sender};

use craft_automation::control::{ControlChannel, ControlRequest, JobId, Reply, result_reply};
use craft_automation::screenshot::{DocumentId, Finished, ScreenshotParams, settle_ms};
use craft_mcp::roots::Access;
use craft_theme_automation::{COMMANDS, Files, list_entry};
use craft_theme_store::{FileId, StoreError};
use craft_ui::runtime::motion;
use craft_ui::runtime::windows::WindowHost;
use serde_json::{Value, json};

use crate::document::DocumentsOutput;
use crate::session::SessionKey;
use crate::window_host::{Call, Wake, Window, WindowCalls, WindowCx, resolve};

/// The methods [`AgentControl`] answers.
pub const METHODS: &[&str] = &["app.quit", "engine.commands", "engine.execute", "ui.inspect", "ui.screenshot"];

/// A command for the worker.
struct Job {
    id: JobId,
    command: String,
    params: Value,
}

/// Agents in the open window: the control channel of the agent link, the worker that runs their commands, and the
/// host calls waiting on the UI thread.
pub struct AgentControl {
    channel: ControlChannel,
    jobs: Sender<Job>,
    finished: Receiver<(JobId, Value)>,
    calls: WindowCalls,
    next_job: JobId,
    next_token: u64,
    /// The files agents may read and write: inside the agent folders; none without usable folders.
    files: Option<Files>,
    /// The shown document as of the last frame with a channel, and how often it changed: a screenshot belongs to it.
    document: (Option<SessionKey>, u64),
}

impl std::fmt::Debug for AgentControl {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AgentControl").field("next_job", &self.next_job).finish_non_exhaustive()
    }
}

impl AgentControl {
    /// Agents' requests from `requests` (the agent link's server), with files inside `files` (none: no file may be
    /// used); `wake` asks the window for a frame when a command needs the UI thread or finished.
    pub fn new(requests: Receiver<ControlRequest>, files: Option<Files>, wake: Wake) -> Self {
        let (jobs, job_queue) = mpsc::channel::<Job>();
        let (done, finished) = mpsc::channel();
        let (call_tx, call_rx) = mpsc::channel::<Call>();
        let worker = std::thread::Builder::new().name("themecraft-agent".into()).spawn(move || {
            for job in job_queue {
                let mut window = Window::new(call_tx.clone(), wake.clone());
                let reply = match craft_theme_automation::run(&mut window, &job.command, &job.params) {
                    Ok(result) => json!({ "ok": true, "result": result }),
                    Err(error) => json!({ "ok": false, "error": error.to_json() }),
                };
                if done.send((job.id, reply)).is_err() {
                    return;
                }
                wake();
            }
        });
        if let Err(error) = worker {
            log::warn!("agents' commands can't run: no worker thread: {error}");
        }
        AgentControl {
            channel: ControlChannel::new(requests),
            jobs,
            finished,
            calls: WindowCalls::new(call_rx),
            next_job: 1,
            next_token: 1,
            files,
            document: (None, 0),
        }
    }

    /// The files agents may read and write from now on (the agent folders changed).
    pub fn set_files(&mut self, files: Option<Files>) {
        self.files = files;
    }

    /// Logic phase: finishes or expires screenshots, runs the requests that came in, answers the host calls of the
    /// commands running and replies to the commands that finished. `inspect` gives `ui.inspect` the window's own part.
    /// Returns what the document steps gave, for the window to act on as it acts on its own steps.
    pub fn drain(&mut self, ctx: &egui::Context, cx: &mut WindowCx<'_>, revision: u64, inspect: &dyn Fn() -> Value) -> DocumentsOutput {
        let document = self.document_of(cx.shown, revision);
        self.channel.captures.note_windows(&WindowHost::of(ctx), document);
        let finished = self.channel.captures.drain(motion::now(), document);
        self.finish_captures(finished);
        let settle = settle_ms(ctx.global_style().animation_time);
        while let Some(req) = self.channel.next_request() {
            let reply = self.handle(ctx, cx, &req, inspect);
            self.channel.settle(req, reply, document, settle);
        }
        let out = self.calls.answer(cx, self.files.as_ref());
        while let Ok((job, reply)) = self.finished.try_recv() {
            self.channel.job_finished(job, &reply);
        }
        out
    }

    /// Takes the saves, imports and exports that landed in a document step's output.
    pub fn take_landed(&mut self, out: &DocumentsOutput) {
        self.calls.take_landed(out);
    }

    /// Takes the deletes that landed ([`LibraryHost::poll`](crate::LibraryHost::poll)) and the delete question
    /// declined ([`DialogOutcome::declined`](crate::DialogOutcome::declined)).
    pub fn take_deletes(&mut self, landed: &[(FileId, Result<(), StoreError>)], declined: Option<&FileId>) {
        self.calls.take_deletes(landed, declined);
    }

    /// UI phase of a pass that will be shown: records the window's geometry and counts a settling pass, then issues
    /// the screenshots that are due. A discarded pass captures nothing.
    pub fn after_pass(&mut self, ctx: &egui::Context, shown: &SessionKey, revision: u64) {
        let document = self.document_of(shown, revision);
        let host = WindowHost::of(ctx);
        self.channel.captures.note_windows(&host, document);
        self.channel.captures.note_pass();
        if ctx.will_discard() {
            return;
        }
        let finished = self.channel.captures.issue(&host, motion::now(), document);
        self.finish_captures(finished);
        if self.channel.captures.any_pending() {
            craft_ui::runtime::frame::request_repaint_after(ctx, 0.016);
        }
    }

    /// The window is closing: pending screenshots are answered.
    pub fn close(&mut self) {
        let finished = self.channel.captures.cancel_all("the application is closing");
        self.finish_captures(finished);
    }

    /// Whether a command's host call waits for a step to land.
    pub fn is_waiting(&self) -> bool {
        self.calls.is_waiting()
    }

    fn document_of(&mut self, shown: &SessionKey, revision: u64) -> Option<DocumentId> {
        if self.document.0.as_ref() != Some(shown) {
            self.document = (Some(shown.clone()), self.document.1 + 1);
        }
        Some(DocumentId::new(self.document.1, revision))
    }

    fn finish_captures(&mut self, finished: Vec<Finished>) {
        if finished.is_empty() {
            return;
        }
        let files = self.files.as_ref();
        self.channel.finish_captures(finished, &mut |path: &str, bytes: &[u8]| {
            let path = std::path::Path::new(path);
            let written = match files {
                Some(files) => files.write(path, bytes),
                None => resolve(None, path, Access::Write),
            };
            written.map(|_| ()).map_err(|error| error.to_json().to_string())
        });
    }

    fn handle(&mut self, ctx: &egui::Context, cx: &WindowCx<'_>, req: &ControlRequest, inspect: &dyn Fn() -> Value) -> Reply {
        match req.method.as_str() {
            "engine.execute" => {
                let Some(command) = req.params.get("command").and_then(Value::as_str) else {
                    return Reply::Done(json!({ "ok": false, "error": { "error": "invalid", "detail": "command" } }));
                };
                let params = req.params.get("params").cloned().unwrap_or_else(|| json!({}));
                let id = self.next_job;
                self.next_job += 1;
                match self.jobs.send(Job { id, command: command.to_owned(), params }) {
                    Ok(()) => Reply::AfterJob(id),
                    Err(_) => Reply::Done(json!({ "ok": false, "error": { "error": "busy" } })),
                }
            }
            "engine.commands" => Reply::from_result(Ok(Value::Array(COMMANDS.iter().map(list_entry).collect()))),
            "ui.inspect" => {
                let documents: Vec<Value> = cx
                    .sessions
                    .iter()
                    .map(|session| {
                        let status = session.status();
                        json!({ "document": session.key().params(), "dirty": status.dirty, "canUndo": status.can_undo, "canRedo": status.can_redo })
                    })
                    .collect();
                let mut view = json!({ "shown": cx.shown.params(), "documents": documents });
                if let (Value::Object(view), Value::Object(own)) = (&mut view, inspect()) {
                    view.extend(own);
                }
                Reply::from_result(Ok(view))
            }
            "ui.screenshot" => match ScreenshotParams::from_params(&req.params) {
                Ok(params) => {
                    let token = self.next_token;
                    self.next_token += 1;
                    Reply::screenshot(token, params, egui::ViewportId::ROOT)
                }
                Err(error) => Reply::from_result(Err(error)),
            },
            "app.quit" => {
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                Reply::from_result(Ok(Value::Null))
            }
            other => Reply::Done(result_reply(Err(format!("unknown method {other}; methods: {}", METHODS.join(", "))))),
        }
    }
}
