//! The add-in: JSON-RPC 2.0 over standard input and output, one message per line (the craft
//! plugin protocol 1, with 1.1's `macros/*` requests and `host/*` calls).
//!
//! While the app waits for the answer to one of its requests, the add-in sends it `host/…`
//! requests of its own and reads their answers before going on: one thread, one stream, in order.

use std::io::{BufRead, Write};

use serde_json::{Value as Json, json};

use crate::host::{Host, HostError};
use crate::model::App;
use crate::ovba::{ModuleKind, Project};
use crate::vba::ast::ProcKind;
use crate::vba::{Interp, Program};

/// Longest line read (a large project in base64 fits).
const MAX_LINE: usize = 256 << 20;

/// The manifest `--manifest` prints.
pub fn manifest() -> Json {
    json!({
        "id": "org.craft.vba",
        "name": "VBA",
        "version": env!("CARGO_PKG_VERSION"),
        "description": "Runs the document's VBA macros (Excel's objects in GridCraft, PowerPoint's in DeckCraft, Word's in WordCraft), and edits and records them (the Developer tab).",
        "author": "Marco Montanari and the craft-vba contributors",
        "apps": ["gridcraft", "deckcraft", "wordcraft"],
        "run": {"command": "./craft-vba"},
        "macros": {"language": "VBA"},
        "commands": []
    })
}

/// The standard input and output, as the [`Host`] macros call.
pub struct Stdio<R: BufRead, W: Write> {
    input: R,
    output: W,
    next: u64,
    /// The app closed the stream.
    pub closed: bool,
}

impl<R: BufRead, W: Write> Stdio<R, W> {
    pub fn new(input: R, output: W) -> Self {
        Stdio { input, output, next: 1, closed: false }
    }

    fn send(&mut self, msg: &Json) -> bool {
        writeln!(self.output, "{msg}").and_then(|_| self.output.flush()).is_ok()
    }

    /// The next message, `None` at the end of the stream.
    fn read(&mut self) -> Option<Json> {
        loop {
            let mut line = Vec::new();
            match std::io::Read::take(&mut self.input, MAX_LINE as u64).read_until(b'\n', &mut line) {
                Ok(0) | Err(_) => {
                    self.closed = true;
                    return None;
                }
                Ok(_) => {
                    if let Ok(v) = serde_json::from_slice::<Json>(&line) {
                        return Some(v);
                    }
                    let text = String::from_utf8_lossy(&line);
                    if !text.trim().is_empty() {
                        eprintln!("craft-vba: ignored a line that isn't JSON");
                    }
                }
            }
        }
    }
}

impl<R: BufRead, W: Write> Host for Stdio<R, W> {
    fn call(&mut self, method: &str, params: Json) -> Result<Json, HostError> {
        let id = format!("h{}", self.next);
        self.next += 1;
        let gone = || HostError { code: -32000, message: "the app closed the connection".into(), data: Json::Null };
        if !self.send(&json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params})) {
            return Err(gone());
        }
        loop {
            let msg = self.read().ok_or_else(gone)?;
            if msg.get("method").is_some() {
                // The app asked something while waiting for us: one thing at a time.
                if let Some(other) = msg.get("id").cloned() {
                    let busy = json!({"jsonrpc": "2.0", "id": other, "error": {"code": -32603, "message": "busy running a macro"}});
                    if !self.send(&busy) {
                        return Err(gone());
                    }
                } else if msg.get("method").and_then(Json::as_str) == Some("shutdown") {
                    self.closed = true;
                    return Err(gone());
                }
                continue;
            }
            if msg.get("id").and_then(Json::as_str) != Some(id.as_str()) {
                continue;
            }
            if let Some(e) = msg.get("error") {
                return Err(HostError {
                    code: e.get("code").and_then(Json::as_i64).unwrap_or(-32000),
                    message: e.get("message").and_then(Json::as_str).unwrap_or("the app refused").to_string(),
                    data: e.get("data").cloned().unwrap_or(Json::Null),
                });
            }
            return Ok(msg.get("result").cloned().unwrap_or(Json::Null));
        }
    }
}

/// A request's error: (code, message, data).
type Fail = (i64, String, Json);

fn fail(message: impl Into<String>) -> Fail {
    (1, message.into(), Json::Null)
}

fn project(app: App, host: &mut dyn Host) -> Result<Option<Project>, Fail> {
    let out = host.call("host/vbaProject/get", json!({})).map_err(|e| (e.code, e.message, e.data))?;
    match out.get("base64").and_then(Json::as_str) {
        Some(b) if !b.is_empty() => {
            let bytes = crate::base64::decode(b).ok_or_else(|| fail(format!("the {}'s VBA project isn't valid base64", app.document())))?;
            Project::read(&bytes).map(Some).map_err(fail)
        }
        _ => Ok(None),
    }
}

fn save(host: &mut dyn Host, p: &Project) -> Result<(), Fail> {
    let bytes = p.write().map_err(fail)?;
    host.call("host/vbaProject/set", json!({"base64": crate::base64::encode(&bytes)})).map(|_| ()).map_err(|e| (e.code, e.message, e.data))
}

fn program(p: &Project) -> Program {
    let sources: Vec<(String, String)> = p.modules.iter().map(|m| (m.name.clone(), m.source.clone())).collect();
    Program::new(&sources)
}

fn str_param<'a>(params: &'a Json, key: &str) -> Result<&'a str, Fail> {
    params.get(key).and_then(Json::as_str).filter(|s| !s.trim().is_empty()).ok_or_else(|| (-32602, format!("`{key}` (text) is required"), Json::Null))
}

/// Answers one request from the app. `initialize` sets `app` from its `host.id`: DeckCraft's
/// macros get PowerPoint's objects, WordCraft's Word's, every other app Excel's.
pub fn handle(app: &mut App, host: &mut dyn Host, method: &str, params: &Json) -> Result<Json, Fail> {
    let doc = app.document();
    match method {
        "initialize" => {
            *app = App::for_host(params.get("host").and_then(|h| h.get("id")).and_then(Json::as_str).unwrap_or(""));
            Ok(
                json!({"protocolVersion": 1, "capabilities": {"macros": {"language": "VBA", "documentEvents":{"version":2}, "debugger":{"version":4,"mode":"live-stack","inspection":"pure-expressions+explicit-immediate"}, "com":{"version":1,"mode":"idispatch-scalar","platform":"host-windows","brokerRequired":true}, "ado":{"version":1,"provider":"GridCraft.SQLite","genericCOM":false}, "userForms": {"version":14,"mode":"cooperative-modal+modeless","runtimeState":22,"designer":"text+ms-oforms-subset"}}}}),
            )
        }
        "commands/run" => Err(fail("craft-vba has no commands of its own; run macros with macros/run")),
        "macros/list" => {
            let Some(p) = project(*app, host)? else { return Ok(json!({"macros": []})) };
            let prog = program(&p);
            let mut macros = Vec::new();
            for m in &prog.modules {
                let kind = p.module(&m.name).map(|x| x.kind).unwrap_or(ModuleKind::Standard);
                if kind == ModuleKind::Class {
                    continue;
                }
                for proc in &m.procs {
                    if proc.kind == ProcKind::Sub && proc.public && proc.params.iter().all(|q| q.optional) {
                        macros.push(json!({"name": format!("{}.{}", m.name, proc.name), "module": m.name, "procedure": proc.name}));
                    }
                }
            }
            Ok(json!({"macros": macros}))
        }
        "macros/forms" => {
            let Some(p) = project(*app, host)? else { return Ok(json!({"forms":[],"unsupported":[]})) };
            p.form_designers().map_err(fail)
        }
        "macros/modules" => {
            let Some(p) = project(*app, host)? else { return Ok(json!({"modules": []})) };
            let prog = program(&p);
            let mut symbols_budget = 2048usize;
            Ok(json!({"modules": p.modules.iter().map(|m| {
                let mut info = prog.debug_module(&m.name);
                let symbols=prog.editor_symbols(&m.name,&mut symbols_budget);
                if let Some(info)=info.as_object_mut() {
                    if let Some(symbols)=symbols.as_object(){for (k,v) in symbols{info.insert(k.clone(),v.clone());}}
                    info.insert("name".into(),json!(m.name));
                    info.insert("kind".into(),json!(m.kind.as_str()));
                    info.insert("source".into(),json!(m.source));
                }
                info
            }).collect::<Vec<_>>()}))
        }
        "macros/debugValidate" => {
            let p = project(*app, host)?.ok_or_else(|| fail("This project has no macros"))?;
            program(&p).debug_validate(params).map_err(fail)?;
            Ok(json!({}))
        }
        "macros/run" | "macros/runEvent" | "macros/runDocumentEvents" => {
            let name = if method == "macros/runDocumentEvents" { "document events" } else { str_param(params, "name")? };
            let p = project(*app, host)?.ok_or_else(|| fail(format!("Cannot run the macro '{name}'. This {doc} has no macros.")))?;
            let prog = program(&p);
            let mut it = Interp::for_app(&prog, host, *app);
            it.register_forms(params.get("forms").unwrap_or(&Json::Null));
            it.register_classes(&p.modules.iter().filter(|m| m.kind == ModuleKind::Class).map(|m| m.name.clone()).collect::<Vec<_>>());
            it.configure_debugger(params.get("debug").unwrap_or(&Json::Null)).map_err(fail)?;
            it.cooperative_events = params.get("cooperativeEvents").and_then(Json::as_bool) == Some(true);
            it.modal_supported = params.get("modal").and_then(Json::as_bool) == Some(true);
            let checkpoint = params.get("persistState").and_then(Json::as_bool) == Some(true);
            if checkpoint {
                it.import_state(params.get("runtime").unwrap_or(&Json::Null)).map_err(fail)?;
            }
            if *app == App::Excel {
                it.register_documents(
                    params.get("context").unwrap_or(&Json::Null),
                    &p.modules.iter().filter(|m| m.kind == ModuleKind::Document).map(|m| m.name.clone()).collect::<Vec<_>>(),
                )
                .map_err(fail)?;
            }
            if method == "macros/runDocumentEvents" {
                let cancelled = it
                    .run_document_events(params.get("events").unwrap_or(&Json::Null))
                    .map_err(|f| (1, f.text(), json!({"module":f.module,"line":f.line,"number":f.number})))?;
                return Ok(if checkpoint { json!({"cancelled":cancelled,"runtime":it.export_state().map_err(fail)?}) } else { json!({"cancelled":cancelled}) });
            }
            if method == "macros/runEvent" {
                if params.get("close").and_then(Json::as_bool) == Some(true) {
                    let form = str_param(params, "form")?;
                    it.close_form(form, 0).map_err(|f| (1, f.text(), json!({"module":f.module,"line":f.line,"number":f.number})))?;
                    return Ok(if checkpoint { json!({"handled":true,"runtime":it.export_state().map_err(fail)?}) } else { json!({"handled":true}) });
                }
                let mut handled = false;
                // One user gesture may raise Change before Click. Both handlers share
                // the same interpreter and the host's single undo/rollback group.
                for event in params.get("before").and_then(Json::as_str).into_iter().chain(std::iter::once(name)) {
                    let (module, procedure) = event.split_once('.').ok_or_else(|| fail("invalid event procedure"))?;
                    if prog.broken.iter().any(|(n, _, _)| n.eq_ignore_ascii_case(module)) {
                        return Err(fail("UserForm module has a compile error"));
                    }
                    if !prog.modules.iter().any(|m| m.name.eq_ignore_ascii_case(module) && m.procs.iter().any(|p| p.name.eq_ignore_ascii_case(procedure))) {
                        continue;
                    }
                    let (m, pr) = it.find(event).map_err(fail)?;
                    it.run(m, pr).map_err(|f| (1, f.text(), json!({"module":f.module,"line":f.line,"number":f.number,"compile":f.compile})))?;
                    handled = true;
                }
                it.settle_events().map_err(|f| (1, f.text(), json!({"module":f.module,"line":f.line,"number":f.number,"compile":f.compile})))?;
                return Ok(if checkpoint { json!({"handled":handled,"runtime":it.export_state().map_err(fail)?}) } else { json!({"handled":handled}) });
            }
            let (m, pr) = it.find(name).map_err(fail)?;
            // From a ribbon button: Excel passes the button (`Sub Go(control As IRibbonControl)`);
            // a macro without parameters runs as it is.
            let mut args = Vec::new();
            if let Some(c) = params.get("control").filter(|c| c.is_object())
                && it.param_count(m, pr) > 0
            {
                let text = |k: &str| -> std::rc::Rc<str> { c.get(k).and_then(Json::as_str).unwrap_or("").into() };
                args.push(it.model.ribbon_control(text("id"), text("tag")));
            }
            match it.run_with(m, pr, args) {
                Ok(()) => Ok(if checkpoint { json!({"runtime":it.export_state().map_err(fail)?}) } else { json!({}) }),
                Err(f) => Err((1, f.text(), json!({"module": f.module, "line": f.line, "number": f.number, "compile": f.compile}))),
            }
        }
        "macros/importForm" => {
            let source = str_param(params, "source")?;
            let text = str_param(params, "frx")?;
            if text.len() > 12 << 20 {
                return Err(fail("FRX input exceeds 12 MiB base64"));
            }
            let bytes = crate::base64::decode(text).ok_or_else(|| fail("invalid FRX base64"))?;
            let form = crate::ovba::form_import::ImportedForm::read(source, &bytes).map_err(fail)?;
            let mut p = project(*app, host)?.unwrap_or_else(Project::new);
            let result = form.install(&mut p).map_err(fail)?;
            save(host, &p)?;
            Ok(result)
        }
        "macros/saveModule" => {
            let name = str_param(params, "name")?;
            let source = params.get("source").and_then(Json::as_str).ok_or_else(|| (-32602, "`source` (text) is required".to_string(), Json::Null))?;
            let mut p = project(*app, host)?.unwrap_or_else(Project::new);
            if p.module(name).is_some_and(|m| m.kind != ModuleKind::Standard) {
                // Document and class modules keep their kind; only their source changes.
                if let Some(m) = p.modules.iter_mut().find(|m| m.name.eq_ignore_ascii_case(name)) {
                    m.source = source.replace("\r\n", "\n").replace('\n', "\r\n");
                }
            } else {
                p.set_module(name, source).map_err(fail)?;
            }
            if matches!(params.get("kind").and_then(Json::as_str), Some("class" | "document"))
                && let Some(m) = p.modules.iter_mut().find(|m| m.name.eq_ignore_ascii_case(name))
            {
                if m.kind == ModuleKind::Document && params.get("kind").and_then(Json::as_str) != Some("document") {
                    return Err(fail("cannot replace a document module with a form"));
                }
                m.kind = if params.get("kind").and_then(Json::as_str) == Some("document") { ModuleKind::Document } else { ModuleKind::Class };
            }
            save(host, &p)?;
            // Saved either way, as the editor does; a compile error is reported alongside.
            let check = crate::vba::parser::parse_module(name, source);
            Ok(match check {
                Ok(_) => json!({}),
                Err((line, message)) => json!({"compileError": {"line": line, "message": format!("Compile error: {message}")}}),
            })
        }
        "macros/deleteModule" => {
            let name = str_param(params, "name")?;
            let mut p = project(*app, host)?.ok_or_else(|| fail(format!("This {doc} has no macros.")))?;
            let detached = params.get("detached") == Some(&json!(true))
                && params.get("context").is_some_and(|c| {
                    c.get("workbook").and_then(Json::as_str).is_some_and(|n| !n.eq_ignore_ascii_case(name))
                        && c.get("sheets")
                            .and_then(Json::as_array)
                            .is_some_and(|s| s.iter().all(|sh| sh.get("codeName").and_then(Json::as_str).is_none_or(|n| !n.eq_ignore_ascii_case(name))))
                });
            if p.module(name).is_some_and(|m| m.kind == ModuleKind::Document) && !detached {
                return Err(fail(format!("{name} belongs to the {doc} and can't be removed")));
            }
            if !p.remove_module(name) {
                return Err(fail(format!("There's no module named {name}")));
            }
            save(host, &p)?;
            Ok(json!({}))
        }
        "macros/record" => {
            let steps = params.get("steps").and_then(Json::as_array).cloned().unwrap_or_default();
            let name = params
                .get("name")
                .and_then(Json::as_str)
                .filter(|n| n.chars().next().is_some_and(char::is_alphabetic) && n.chars().all(|c| c.is_alphanumeric() || c == '_'))
                .unwrap_or("Macro1");
            let source = match *app {
                App::Word => crate::record::record_word(name, &steps),
                App::PowerPoint => crate::record::record_powerpoint(name, &steps),
                App::Excel => crate::record::record(name, &steps),
            };
            Ok(json!({"source": source}))
        }
        other => Err((-32601, format!("unknown method {other}"), Json::Null)),
    }
}

/// Serves the app until it closes the stream or says `shutdown`.
pub fn serve<R: BufRead, W: Write>(input: R, output: W) {
    let mut io = Stdio::new(input, output);
    let mut app = App::default();
    while let Some(msg) = io.read() {
        let Some(method) = msg.get("method").and_then(Json::as_str).map(str::to_string) else { continue };
        let Some(id) = msg.get("id").cloned() else {
            if method == "shutdown" {
                return;
            }
            continue;
        };
        let params = msg.get("params").cloned().unwrap_or(Json::Null);
        // A bug here must cost the request, never the add-in.
        let answer = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| handle(&mut app, &mut io, &method, &params)))
            .unwrap_or_else(|_| Err(fail("craft-vba hit an internal error")));
        let reply = match answer {
            Ok(result) => json!({"jsonrpc": "2.0", "id": id, "result": result}),
            Err((code, message, data)) => {
                let mut e = json!({"code": code, "message": message});
                if let (false, Some(o)) = (data.is_null(), e.as_object_mut()) {
                    o.insert("data".into(), data);
                }
                json!({"jsonrpc": "2.0", "id": id, "error": e})
            }
        };
        if io.closed || !io.send(&reply) {
            return;
        }
    }
}
