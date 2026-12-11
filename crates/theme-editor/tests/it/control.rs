//! Agents in the open window: `engine.execute` runs the command layer on the window, an edit is one undo step the
//! person sees and one save; the command ids the GUI also has run the GUI's action; a frame with nothing asked changes
//! nothing. Over an inline watch of a temp suite folder, with the window's frames run by hand.

use crate::fixtures::DiskFiles;
use craft_automation::control::{ControlRequest, ControlResponse};
use craft_behavior::edit_history::Step;
use craft_mcp::roots::Roots;
use craft_theme::ThemeId;
use craft_theme_automation::{COMMANDS, Files};
use craft_theme_editor::{
    AgentControl, DeleteDialog, DocumentCx, DocumentsOutput, Held, LibraryHost, SessionKey, Sessions, ThemeCommands, ThemeDocuments, ThemeLibrary,
    ThemeList, WindowCx, WorkspaceCommands,
};
use craft_theme_store::{FileId, Store, StoreOptions, SuiteClient, SuiteDir, SuiteWatch};
use craft_ui::contract::CommandSet as _;
use craft_ui::contract::Tracked;
use craft_ui::dialog::DialogHost;
use craft_ui::testing::trial;
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::path::Path;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender};
use std::time::Duration;

const THEME: &str = r##"{"schema":"craft-design-theme","schema_version":1,"id":"mine","name":"Mine","version":1,"variants":"dark",
"seeds":{"accent":"#4b8bf5","neutral":"#26262a","status":{"good":"#3fd6b8","warn":"#ffc14d","bad":"#ff6259","info":"#4b8bf5"}}}"##;

fn id(text: &str) -> ThemeId {
    ThemeId::parse_user(text).unwrap()
}

/// A window's document state over a suite folder with the library theme `mine` shown, and agents connected.
struct Window {
    ctx: egui::Context,
    suite: SuiteClient,
    files: DiskFiles,
    library: ThemeLibrary,
    list: Tracked<ThemeList>,
    sessions: Sessions,
    wanted: Option<ThemeId>,
    shown: SessionKey,
    documents: ThemeDocuments,
    library_host: LibraryHost,
    control: AgentControl,
    requests: Sender<ControlRequest>,
}

impl Window {
    fn over(dir: &Path) -> Window {
        let mut store = Store::open(&SuiteDir::at(dir), StoreOptions::new("test 1.0"));
        store.import(THEME.as_bytes(), false).unwrap();
        let (requests, received) = std::sync::mpsc::channel();
        let roots = Roots::new(&[dir.to_path_buf()], &[dir.to_path_buf()]).unwrap();
        let mut window = Window {
            ctx: egui::Context::default(),
            suite: SuiteClient::new(SuiteWatch::inline(store, || {})),
            files: DiskFiles::default(),
            library: ThemeLibrary::new(),
            list: Tracked::default(),
            sessions: Sessions::default(),
            wanted: Some(id("mine")),
            shown: SessionKey::from(ThemeId::suite_default()),
            documents: ThemeDocuments::new(),
            library_host: LibraryHost::new(),
            control: AgentControl::new(received, Some(Files::Confined(roots)), Arc::new(|| {})),
            requests,
        };
        for _ in 0..3 {
            window.frame();
        }
        assert_eq!(window.shown, SessionKey::from(id("mine")), "the library theme is shown");
        window
    }

    fn take(&mut self, out: DocumentsOutput) {
        self.control.take_landed(&out);
        if let Some(show) = out.show {
            self.shown = show;
        }
    }

    /// One frame of the window: the library takes the suite's snapshot, the documents and the Library panel's host
    /// their answers, then the agents' requests and their commands' host calls run.
    fn frame(&mut self) {
        self.suite.sync();
        let held = Held::new(&mut self.list, &mut self.sessions, &mut self.wanted, &self.shown);
        let synced = self.library.sync(&mut self.suite, held);
        if let Some(show) = synced.show {
            self.shown = SessionKey::Theme(show);
        }
        let cx = DocumentCx::new(&mut self.suite, &self.files, &mut self.library, &self.list, &mut self.sessions, &self.shown);
        let out = self.documents.poll(cx);
        self.take(out);
        let deleted = self.library_host.poll(&self.suite);
        self.control.take_deletes(&deleted, None);
        let revision = self.sessions.get(&self.shown).map_or(0, |session| session.revision());
        let shown = self.shown.clone();
        let mut cx = WindowCx::new(
            &mut self.suite,
            &self.files,
            &mut self.library,
            &self.list,
            &mut self.sessions,
            &mut self.documents,
            &mut self.library_host,
            &shown,
        );
        let ctx = self.ctx.clone();
        let mut out = DocumentsOutput::default();
        let mut pass = ctx.run_pass(egui::RawInput::default(), |ctx| out = self.control.drain(ctx, &mut cx, revision, &|| json!({})));
        pass.textures_delta.clear();
        self.take(out);
    }

    /// Sends `method` with `params`, as the agent link's server does.
    fn send(&mut self, method: &str, params: Value) -> Receiver<ControlResponse> {
        let (request, reply) = ControlRequest::new(method, params);
        self.requests.send(request).unwrap();
        reply
    }

    /// Runs frames until `reply` arrives: the worker runs the command while the window answers its host calls.
    fn wait(&mut self, reply: &Receiver<ControlResponse>) -> Value {
        for _ in 0..400 {
            self.frame();
            if let Ok(answer) = reply.recv_timeout(Duration::from_millis(2)) {
                self.frame();
                return answer;
            }
        }
        panic!("no reply");
    }

    fn execute(&mut self, command: &str, params: Value) -> Value {
        let reply = self.send("engine.execute", json!({ "command": command, "params": params }));
        self.wait(&reply)
    }
}

/// `engine.execute theme.edit` is one undo step in the shown draft and one save of the next version; Undo restores the
/// seed.
#[trial]
fn an_agent_edit_is_one_undo_step_and_one_save() {
    let dir = tempfile::tempdir().unwrap();
    let mut window = Window::over(dir.path());
    let before = window.sessions.get(id("mine")).unwrap().draft().seeds.accent;
    assert!(!window.sessions.get(id("mine")).unwrap().can_undo());
    let reply = window.execute("theme.edit", json!({ "theme": "mine", "ops": [{ "seed": "accent", "color": "#ff0000" }] }));
    assert_eq!(reply["ok"], json!(true), "{reply}");
    assert_eq!((reply["result"]["version"].clone(), reply["result"]["changed"].clone()), (json!(2), json!(true)), "{reply}");
    let session = window.sessions.get_mut(id("mine")).unwrap();
    assert!(!session.is_dirty(), "saved");
    assert_eq!(session.saved().version, 2);
    assert_ne!(session.draft().seeds.accent, before, "the person sees the edit");
    let on_disk: Value = serde_json::from_slice(&std::fs::read(dir.path().join("library").join("mine.json")).unwrap()).unwrap();
    assert_eq!(on_disk["version"], json!(2), "one save");
    assert!(session.step(Step::Undo), "the edit is an undo step");
    assert_eq!(session.draft().seeds.accent, before, "Undo restores the seed");
    assert!(!session.can_undo(), "the edit was one step");
}

/// The command ids both the command layer and the GUI's menus have are exactly these, and each runs the GUI's action
/// (New Theme's copy, shown once listed); the commands named like a GUI action run that action too: Export › Theme
/// File's file, Use in All Apps' suite choice, Delete's question.
#[trial]
fn shared_command_ids_run_the_gui_action() {
    let gui: BTreeSet<String> =
        ThemeCommands::defs().unwrap().into_iter().chain(WorkspaceCommands::defs().unwrap()).map(|def| def.command.id.to_string()).collect();
    let shared: BTreeSet<&str> = COMMANDS.iter().map(|spec| spec.id).filter(|id| gui.contains(*id)).collect();
    assert_eq!(shared, BTreeSet::from(["theme.new"]), "a new shared id needs its GUI action covered here");
    let dir = tempfile::tempdir().unwrap();
    let mut window = Window::over(dir.path());

    let made = window.execute("theme.new", json!({ "base": "mine", "name": "Second" }));
    assert_eq!(made["result"]["theme"], json!("second"), "{made}");
    for _ in 0..5 {
        window.frame();
    }
    assert_eq!(window.shown, SessionKey::from(id("second")), "New Theme shows the new theme");
    assert_eq!(window.list.get(&id("second")).unwrap().theme.based_on.as_ref().map(|on| on.id.clone()), Some(id("mine")));

    let exported = window.execute("theme.exportTheme", json!({ "theme": "mine", "path": "out.json" }));
    assert_eq!(exported["ok"], json!(true), "{exported}");
    let file = craft_theme::format::parse_shared(&std::fs::read(dir.path().join("out.json")).unwrap()).unwrap();
    assert_eq!(file.theme.id, id("mine"), "Export writes the theme file");

    let used = window.execute("themeWorkspace.use", json!({ "theme": "mine" }));
    assert_eq!(used["ok"], json!(true), "{used}");
    assert_eq!(window.suite.accepted().suite.theme_dark, Some(id("mine")), "the suite's dark theme is mine");

    let reply = window.send("engine.execute", json!({ "command": "themeWorkspace.deleteFromLibrary", "params": { "theme": "second" } }));
    // The command runs on the link's worker, so the question opens after however many frames that takes.
    let mut dialogs = DialogHost::new();
    for _ in 0..400 {
        window.frame();
        let _ = window.library_host.on_dialog_host(&mut dialogs, &window.suite);
        if dialogs.get_mut::<DeleteDialog>().is_some() {
            break;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(dialogs.get_mut::<DeleteDialog>().is_some(), "Delete asks the person first");
    window.control.take_deletes(&[], Some(&FileId::Theme(id("second"))));
    let declined = window.wait(&reply);
    assert_eq!(declined["result"]["deleted"], json!(false), "Cancel deletes nothing: {declined}");
}

/// An agent cannot close the app: `app.quit` is an unknown method and the window stays open.
#[trial]
fn an_agent_cannot_quit_the_app() {
    let dir = tempfile::tempdir().unwrap();
    let mut window = Window::over(dir.path());
    let reply = window.send("app.quit", json!({}));
    let reply = window.wait(&reply);
    assert_eq!(reply["ok"], json!(false), "{reply}");
    assert!(reply["error"].as_str().unwrap().contains("unknown method app.quit"), "{reply}");
    assert!(!window.ctx.input(|input| input.viewport().close_requested()));
}

/// With agents connected and nothing asked, a frame writes no tracked value and asks for no repaint.
#[trial]
fn an_idle_frame_with_the_link_on_runs_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let mut window = Window::over(dir.path());
    let list = window.list.revision().count;
    let session = window.sessions.get(id("mine")).unwrap().revision();
    for _ in 0..3 {
        window.frame();
    }
    let ctx = window.ctx.clone();
    let shown = window.shown.clone();
    let mut cx = WindowCx::new(
        &mut window.suite,
        &window.files,
        &mut window.library,
        &window.list,
        &mut window.sessions,
        &mut window.documents,
        &mut window.library_host,
        &shown,
    );
    let control = &mut window.control;
    let mut output = ctx.run_pass(egui::RawInput::default(), |ctx| {
        let _ = control.drain(ctx, &mut cx, session, &|| json!({}));
    });
    output.textures_delta.clear();
    let delay = output.viewport_output.get(&egui::ViewportId::ROOT).map_or(Duration::MAX, |viewport| viewport.repaint_delay);
    assert_eq!(delay, Duration::MAX, "an idle drain asks for no frame");
    assert_eq!(window.list.revision().count, list, "the list is not written");
    assert_eq!(window.sessions.get(id("mine")).unwrap().revision(), session, "the draft is not written");
}
