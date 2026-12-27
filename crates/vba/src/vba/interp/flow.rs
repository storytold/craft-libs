//! Structured error recovery keeps the failed block/loop live while the handler executes.
//! GoSub also retains its Rust continuation; neither operation replays preceding writes.
use super::{END, ExitKind, Fail, Flow, Interp, Line, OnErr, Stmt, Ty, Value, VbaError, X, compile_err, debugger, expression_types};

// Innermost first. A leaf points just past the label; each parent points at
// the enclosing statement, whose header must not be executed on the way in.
type Route<'b> = Vec<(&'b [Line], usize)>;

fn route<'b>(lines: &'b [Line], label: &str) -> Option<Route<'b>> {
    for (i, line) in lines.iter().enumerate() {
        let child = match &line.stmt {
            Stmt::Label(n) if n.eq_ignore_ascii_case(label) => return Some(vec![(lines, i + 1)]),
            Stmt::If { branches, otherwise } => branches.iter().map(|(_, b)| b).chain(otherwise.iter()).find_map(|b| route(b, label)),
            Stmt::Select { cases, otherwise, .. } => cases.iter().map(|(_, b)| b).chain(otherwise.iter()).find_map(|b| route(b, label)),
            Stmt::For { body, .. } | Stmt::ForEach { body, .. } | Stmt::Do { body, .. } | Stmt::While { body, .. } | Stmt::With { body, .. } => {
                route(body, label)
            }
            _ => None,
        };
        if let Some(mut path) = child {
            path.push((lines, i));
            return Some(path);
        }
    }
    None
}

impl<'a> Interp<'a> {
    fn procedure_body(&self) -> X<&'a [Line]> {
        let f = self.frame()?;
        self.prog
            .modules
            .get(f.module)
            .and_then(|m| m.procs.get(f.procedure))
            .map(|p| p.body.as_slice())
            .ok_or_else(|| self.fail(compile_err("Missing procedure body")))
    }
    fn control_enter(&mut self) -> X<()> {
        if self.control_depth >= 128 {
            return Err(self.fail(VbaError::new(28)));
        }
        self.control_depth += 1;
        Ok(())
    }
    pub(super) fn run_body(&mut self, body: &[Line]) -> X<()> {
        match self.block(body)? {
            Flow::Next | Flow::Exit(_) => Ok(()),
            Flow::End => Err(Fail { err: VbaError::with(END, "End"), line: 0, module: 0, fatal: true, debug_seen: false }),
            Flow::Return => Err(self.fail(VbaError::new(3))),
            _ => Err(self.fail(VbaError::new(20))),
        }
    }
    fn run_label(&mut self, body: &[Line], label: &str) -> X<Flow> {
        let mut path = route(body, label).ok_or_else(|| self.fail(compile_err(format!("Label not defined ({label})"))))?;
        self.follow(&mut path)
    }
    fn follow(&mut self, path: &mut Route<'_>) -> X<Flow> {
        let (lines, i) = path.pop().ok_or_else(|| self.fail(compile_err("Missing jump target")))?;
        self.block_from(lines, i, std::mem::take(path))
    }
    // Active blocks handle their own jumps. Only enter here when the
    // destination is inside a block whose header the jump bypassed.
    fn enter_at_label(&mut self, line: &Line, path: &mut Route<'_>) -> X<Flow> {
        if matches!(line.stmt, Stmt::With { .. }) {
            if let Some(f) = self.frame_mut() {
                f.with.push((Value::Nothing, expression_types::Shape::scalar(Ty::Object)));
            }
            let result = self.follow(path);
            if let Some(f) = self.frame_mut() {
                f.with.pop();
            }
            return result;
        }
        let flow = self.follow(path)?;
        match (&line.stmt, flow) {
            (Stmt::For { .. } | Stmt::ForEach { .. }, Flow::Next) => Err(self.fail(VbaError::new(92))),
            (Stmt::For { .. } | Stmt::ForEach { .. }, Flow::Exit(ExitKind::For)) | (Stmt::Do { .. }, Flow::Exit(ExitKind::Do)) => Ok(Flow::Next),
            (Stmt::Do { post, .. }, Flow::Next) => {
                if let Some((until, c)) = post
                    && self.cond(c)? == *until
                {
                    return Ok(Flow::Next);
                }
                self.tick()?;
                self.exec(line)
            }
            (Stmt::While { .. }, Flow::Next) => {
                self.tick()?;
                self.exec(line)
            }
            (_, other) => Ok(other),
        }
    }
    pub(super) fn gosub(&mut self, label: &str) -> X<Flow> {
        let body = self.procedure_body()?;
        self.control_enter()?;
        let saved_with = if let Some(f) = self.frame_mut() {
            f.gosub_depth += 1;
            std::mem::take(&mut f.with)
        } else {
            Vec::new()
        };
        let result = self.run_label(body, label);
        if let Some(f) = self.frame_mut() {
            f.gosub_depth = f.gosub_depth.saturating_sub(1);
            f.with = saved_with;
        }
        self.control_depth = self.control_depth.saturating_sub(1);
        result.map(|flow| match flow {
            Flow::Return => Flow::Next,
            Flow::Next => Flow::Exit(ExitKind::Sub),
            other => other,
        })
    }
    fn handle_failure(&mut self, fail: Fail) -> X<Flow> {
        let f = self.frame()?;
        if fail.fatal || f.handling {
            return Err(fail);
        }
        let handler = f.on_error.clone();
        if matches!(handler, OnErr::Off) {
            return Err(fail);
        }
        self.err = (fail.err.number, fail.err.description.clone(), self.prog.modules.get(fail.module).map(|m| m.name.clone()).unwrap_or_default());
        let OnErr::GoTo(label) = handler else {
            return Ok(Flow::ResumeNext);
        };
        let body = self.procedure_body()?;
        self.control_enter()?;
        let saved_with = if let Some(f) = self.frame_mut() {
            f.handling = true;
            std::mem::take(&mut f.with)
        } else {
            Vec::new()
        };
        let result = self.run_label(body, &label);
        if let Some(f) = self.frame_mut() {
            f.with = saved_with;
        }
        self.control_depth = self.control_depth.saturating_sub(1);
        match result? {
            flow @ (Flow::Resume | Flow::ResumeNext | Flow::ResumeLabel(_)) => {
                if let Some(f) = self.frame_mut() {
                    f.handling = false;
                }
                self.err = (0, String::new(), String::new());
                Ok(flow)
            }
            // Falling off a handler exits its procedure, rather than retrying the failed block.
            Flow::Next => Ok(Flow::Exit(ExitKind::Sub)),
            other => Ok(other),
        }
    }
    fn block_from<'b>(&mut self, lines: &'b [Line], start: usize, mut path: Route<'b>) -> X<Flow> {
        let mut i = start;
        while let Some(line) = lines.get(i) {
            if let Some(f) = self.frame_mut() {
                f.line = line.line;
            }
            self.tick()?;
            if path.is_empty()
                && let Some(target) = self.debug_before(line, lines)?
            {
                i = target;
                continue;
            }
            let outcome = if path.is_empty() { self.exec(line) } else { self.enter_at_label(line, &mut path) }.and_then(|flow| {
                self.pump_document_events()?;
                self.collect_classes()?;
                Ok(flow)
            });
            let flow = match outcome {
                Ok(flow) => flow,
                Err(mut fail) => {
                    if !fail.debug_seen {
                        fail.debug_seen = true;
                        match self.debug_failure(&fail, lines)? {
                            debugger::Resume::Retry => continue,
                            debugger::Resume::Jump(target) => {
                                i = target;
                                continue;
                            }
                            debugger::Resume::Run => {}
                        }
                    }
                    self.handle_failure(fail)?
                }
            };
            match flow {
                Flow::Next | Flow::ResumeNext if !self.frames.last().is_some_and(|f| f.handling) => i += 1,
                Flow::Resume if !self.frames.last().is_some_and(|f| f.handling) => {}
                Flow::ResumeLabel(_) if self.frames.last().is_some_and(|f| f.handling) => return Ok(flow),
                Flow::ResumeLabel(label) | Flow::GoTo(label) => {
                    path = match route(lines, &label) {
                        Some(found) => found,
                        None => return Ok(Flow::GoTo(label)),
                    };
                    let Some((_, index)) = path.pop() else { return Err(self.fail(compile_err("Missing jump target"))) };
                    i = index;
                }
                Flow::Next => i += 1,
                other => return Ok(other),
            }
        }
        Ok(Flow::Next)
    }
    pub(super) fn block(&mut self, lines: &[Line]) -> X<Flow> {
        self.block_from(lines, 0, Vec::new())
    }
}
