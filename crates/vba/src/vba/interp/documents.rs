//! Excel document modules bind to persisted code names, not mutable tab labels.
use super::{ArgVal, BTreeMap, Failure, Interp, Model, Obj, Ty, Value, VbaError, X, compile_err, slot};
use crate::excel::{XlObj, XlRange, parse_a1};
use serde_json::Value as Json;
#[derive(Clone)]
pub(super) enum Document {
    Workbook,
    Sheet(usize),
}
impl Interp<'_> {
    pub fn register_documents(&mut self, context: &Json, names: &[String]) -> Result<(), String> {
        if context.is_null() {
            return Ok(());
        }
        if let Some(id) = context.get("workbookUid") {
            let id = id.as_str().and_then(|n| n.parse::<u64>().ok()).filter(|n| *n > 0).ok_or("Invalid workbook identity")?;
            if let Model::Excel(x) = &mut self.model {
                x.owner_uid = Some(id);
            }
        }
        if let Model::Excel(x) = &mut self.model
            && let Some(enabled) = context.get("eventsEnabled").and_then(Json::as_bool)
        {
            x.events_disabled = !enabled;
        }
        let mut docs = BTreeMap::new();
        let prog = self.prog;
        let mut add = |name: &str, document: Document| -> Result<(), String> {
            if name.len() > 256 {
                return Err("Document code name exceeds 256 bytes".into());
            }
            if let Some(mi) = prog.modules.iter().position(|m| m.name.eq_ignore_ascii_case(name)).filter(|_| names.iter().any(|n| n.eq_ignore_ascii_case(name)))
                && docs.insert(mi, document).is_some()
            {
                return Err("Ambiguous document code name".into());
            }
            Ok(())
        };
        if let Some(name) = context.get("workbook").and_then(Json::as_str) {
            add(name, Document::Workbook)?;
        }
        let sheets = context.get("sheets").and_then(Json::as_array).filter(|a| a.len() <= 1024).ok_or("Invalid document context")?;
        for sh in sheets {
            if let Some(code) = sh.get("codeName").and_then(Json::as_str) {
                let name = sh.get("name").and_then(Json::as_str).filter(|n| n.len() <= 256).ok_or("Invalid sheet identity")?;
                let Model::Excel(excel) = &mut self.model else {
                    return Err("Excel document context requires Excel".into());
                };
                add(code, Document::Sheet(excel.sheet_id(name)))?;
            }
        }
        let track = docs.keys().any(|mi| {
            self.prog.modules.get(*mi).is_some_and(|m| {
                m.procs.iter().any(|p| {
                    matches!(
                        p.name.to_ascii_lowercase().as_str(),
                        "workbook_activate"
                            | "workbook_deactivate"
                            | "workbook_beforesave"
                            | "workbook_beforeclose"
                            | "worksheet_change"
                            | "workbook_sheetchange"
                            | "worksheet_selectionchange"
                            | "workbook_sheetselectionchange"
                            | "worksheet_activate"
                            | "worksheet_deactivate"
                            | "workbook_sheetactivate"
                            | "workbook_sheetdeactivate"
                    )
                })
            })
        });
        self.documents = docs;
        if let Model::Excel(x) = &mut self.model {
            x.track_events = track;
            x.form_pending = track || !self.forms.is_empty();
        }
        Ok(())
    }
    pub(super) fn document_value(&mut self, mi: usize) -> Option<Value> {
        let object = match self.documents.get(&mi)?.clone() {
            Document::Workbook => XlObj::Workbook,
            Document::Sheet(sheet) => XlObj::Worksheet(sheet),
        };
        Some(Value::Object(Obj::Xl(object)))
    }
    fn document_proc(&mut self, module: Option<&str>, name: &str, args: Vec<ArgVal>) -> X<Value> {
        let Some(module) = module else {
            return Ok(Value::Empty);
        };
        if let Some((_, _, why)) = self.prog.broken.iter().find(|(n, _, _)| n.eq_ignore_ascii_case(module)) {
            return Err(self.fail(compile_err(why.clone())));
        }
        let Some(mi) = self.module_index(module).filter(|mi| self.documents.contains_key(mi)) else {
            return Ok(Value::Empty);
        };
        let Some(pi) = self.prog.modules.get(mi).and_then(|m| m.procs.iter().position(|p| p.name.eq_ignore_ascii_case(name))) else {
            return Ok(Value::Empty);
        };
        self.call_proc(mi, pi, args, Vec::new())
    }
    fn document_event(&mut self, event: &Json) -> X<bool> {
        if self.document_event_depth >= 32 {
            return Err(self.fail(VbaError::with(28, "Document events nested too deeply")));
        }
        self.document_event_depth += 1;
        let result = self.document_event_inner(event);
        self.document_event_depth = self.document_event_depth.saturating_sub(1);
        result
    }
    fn document_event_inner(&mut self, event: &Json) -> X<bool> {
        if !self.events_enabled() {
            return Ok(false);
        }
        let kind = event.get("kind").and_then(Json::as_str).ok_or_else(|| self.fail(VbaError::new(5)))?;
        let book = event.get("workbook").and_then(Json::as_str);
        let code = event.get("codeName").and_then(Json::as_str);
        match kind {
            "WorkbookActivate" | "WorkbookDeactivate" => {
                self.document_proc(book, if kind == "WorkbookActivate" { "Workbook_Activate" } else { "Workbook_Deactivate" }, Vec::new())?;
            }
            "Open" => {
                self.document_proc(book, "Workbook_Open", Vec::new())?;
            }
            "BeforeSave" => {
                let ui = event.get("saveAsUI").and_then(Json::as_bool).unwrap_or(false);
                let cancel = slot(Value::Bool(false), Ty::Boolean);
                self.document_proc(book, "Workbook_BeforeSave", vec![ArgVal::Val(Value::Bool(ui)), ArgVal::Ref(cancel.clone())])?;
                return self.x(cancel.borrow().value.to_bool());
            }
            "BeforeClose" => {
                let cancel = slot(Value::Bool(false), Ty::Boolean);
                self.document_proc(book, "Workbook_BeforeClose", vec![ArgVal::Ref(cancel.clone())])?;
                return self.x(cancel.borrow().value.to_bool());
            }
            "Change" | "SelectionChange" => {
                let name = event.get("sheet").and_then(Json::as_str).filter(|s| s.len() <= 256).ok_or_else(|| self.fail(VbaError::new(5)))?;
                let raw = if let Some(ranges) = event.get("ranges") {
                    ranges.as_array().filter(|a| !a.is_empty() && a.len() <= 1024).cloned().ok_or_else(|| self.fail(VbaError::new(5)))?
                } else {
                    vec![event.get("range").cloned().unwrap_or(Json::Null)]
                };
                let coords = raw.iter().map(|v| v.as_str().and_then(parse_a1).ok_or_else(|| self.fail(VbaError::new(5)))).collect::<X<Vec<_>>>()?;
                let Model::Excel(x) = &mut self.model else {
                    return Err(self.fail(VbaError::new(438)));
                };
                let sheet = x.sheet_id(name);
                let ranges = coords.into_iter().map(|(r1, c1, r2, c2)| XlRange { sheet, r1, c1, r2, c2 }).collect::<Vec<_>>();
                let object = if ranges.len() == 1 {
                    XlObj::Range(*ranges.first().ok_or_else(|| self.fail(VbaError::new(5)))?)
                } else {
                    XlObj::MultiRange(ranges.into())
                };
                let target = Value::Object(Obj::Xl(object));
                self.document_proc(code, if kind == "Change" { "Worksheet_Change" } else { "Worksheet_SelectionChange" }, vec![ArgVal::Val(target.clone())])?;
                if self.events_enabled() {
                    self.document_proc(
                        book,
                        if kind == "Change" { "Workbook_SheetChange" } else { "Workbook_SheetSelectionChange" },
                        vec![ArgVal::Val(Value::Object(Obj::Xl(XlObj::Worksheet(sheet)))), ArgVal::Val(target)],
                    )?;
                }
            }
            "Activate" | "Deactivate" => {
                self.document_proc(code, if kind == "Activate" { "Worksheet_Activate" } else { "Worksheet_Deactivate" }, Vec::new())?;
                if let Some(name) = event.get("sheet").and_then(Json::as_str)
                    && self.events_enabled()
                {
                    let Model::Excel(x) = &mut self.model else {
                        return Err(self.fail(VbaError::new(438)));
                    };
                    let sheet = x.sheet_id(name);
                    self.document_proc(
                        book,
                        if kind == "Activate" { "Workbook_SheetActivate" } else { "Workbook_SheetDeactivate" },
                        vec![ArgVal::Val(Value::Object(Obj::Xl(XlObj::Worksheet(sheet))))],
                    )?;
                }
            }
            _ => return Err(self.fail(VbaError::with(5, "Unsupported document event"))),
        }
        Ok(false)
    }
    fn events_enabled(&self) -> bool {
        matches!(&self.model,Model::Excel(x) if !x.events_disabled)
    }
    fn workbook_before(&mut self, kind: &str) -> X<bool> {
        let book = self
            .documents
            .iter()
            .find_map(|(mi, doc)| if matches!(doc, Document::Workbook) { self.prog.modules.get(*mi).map(|m| m.name.clone()) } else { None });
        let cancel = self.document_event(&serde_json::json!({"kind":kind,"workbook":book,"saveAsUI":false}))?;
        self.pump_document_events()?;
        Ok(cancel)
    }
    pub(super) fn workbook_operation(&mut self, method: &str, vals: Vec<Value>, named: Vec<(String, Value)>) -> X<Value> {
        // Validate before events; programmatic SaveAs never displays a Save As dialog.
        let params = crate::excel::Excel::workbook_arguments(method, &vals, &named);
        let params = self.x(params)?;
        self.pump_document_events()?;
        if method == "close" && self.workbook_before("BeforeClose")? {
            return Ok(Value::Empty);
        }
        let saves = if method == "close" {
            if params.get("save").and_then(Json::as_bool) == Some(true) {
                let saved = self.model.member(self.host, &Obj::Xl(XlObj::Workbook), "saved", &[], &[]);
                !self.x(saved)?.to_bool().map_err(|e| self.fail(e))?
            } else {
                false
            }
        } else {
            true
        };
        if saves && self.workbook_before("BeforeSave")? {
            return Ok(Value::Empty);
        }
        let flushed = self.model.flush(self.host);
        self.x(flushed)?;
        let result = self.model.member(self.host, &Obj::Xl(XlObj::Workbook), method, &vals, &named);
        self.x(result)
    }
    pub(super) fn pump_document_events(&mut self) -> X<()> {
        let tracking = matches!(&self.model,Model::Excel(x) if x.track_events);
        if !tracking {
            return Ok(());
        }
        // Flush even while disabled: suppressed writes must never be delivered after re-enable.
        let flushed = self.model.flush(self.host);
        self.x(flushed)?;
        let mut ready = std::collections::VecDeque::new();
        for _ in 0..1024 {
            if ready.is_empty()
                && let Model::Excel(x) = &mut self.model
            {
                ready = std::mem::take(&mut x.events);
            }
            let event = ready.pop_front();
            let Some(event) = event else {
                return Ok(());
            };
            self.document_event(&event)?;
        }
        Err(self.fail(VbaError::with(7, "Too many document events")))
    }
    pub fn run_document_events(&mut self, events: &Json) -> Result<bool, Failure> {
        let result = (|| -> X<bool> {
            let events = events.as_array().filter(|a| a.len() <= 1024).ok_or_else(|| self.fail(VbaError::new(5)))?;
            let mut cancelled = false;
            for event in events {
                cancelled |= self.document_event(event)?;
                self.pump_document_events()?;
            }
            self.collect_classes()?;
            Ok(cancelled)
        })();
        let cancelled = result.as_ref().copied().unwrap_or(false);
        self.complete_run(result.map(|_| Value::Empty), 0).map(|()| cancelled)
    }
    /// Host-side bound-cell writes may exist even when no form handler is defined.
    pub fn settle_events(&mut self) -> Result<(), Failure> {
        let result = self.pump_document_events().and_then(|()| self.collect_classes()).map(|()| Value::Empty);
        self.complete_run(result, 0)
    }
}
