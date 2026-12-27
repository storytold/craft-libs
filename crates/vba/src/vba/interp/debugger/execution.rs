//! Live pause checkpoints and fault inspection. Relocation never crosses a Rust continuation.
use super::{BTreeMap, BTreeSet, Fail, Interp, Json, Line, OnErr, Resume, VbaError, X, clipped, json};
impl Interp<'_> {
    pub(in crate::vba::interp) fn debug_targets(&self, lines: &[Line]) -> BTreeMap<u32, usize> {
        if self.frames.last().is_none_or(|f| f.handling || f.gosub_depth > 0) {
            return BTreeMap::new();
        }
        let mut targets = BTreeMap::new();
        let mut duplicates = BTreeSet::new();
        for (i, line) in lines.iter().enumerate().take(4096) {
            if targets.insert(line.line, i).is_some() {
                duplicates.insert(line.line);
            }
        }
        targets.retain(|line, _| !duplicates.contains(line));
        targets
    }
    pub(in crate::vba::interp) fn debug_tick(&mut self) -> X<()> {
        // Back-edge ticks also cover empty loops. Ordinary runs and Immediate do not poll.
        if !self.steps.is_multiple_of(1024) || self.frames.is_empty() || self.debugger.is_none() {
            return Ok(());
        }
        let answer = self.host.call("host/debugPoll", json!({})).map_err(|e| {
            let mut f = self.fail(VbaError::with(0, e.message));
            f.fatal = true;
            f
        })?;
        if answer.get("pause").and_then(Json::as_bool) != Some(true) {
            return Ok(());
        }
        let Some(mut d) = self.debugger.take() else {
            return Ok(());
        };
        d.sequence = d.sequence.saturating_add(1);
        d.frame = self.frames.len() - 1;
        d.targets.clear();
        d.fault = None;
        // This checkpoint may be inside a loop header/native expression continuation.
        // Step to a source statement before relocating the program counter.
        self.debug_wait(d, "pause-request", None)?;
        Ok(())
    }
    pub(in crate::vba::interp) fn debug_failure(&mut self, fail: &Fail, lines: &[Line]) -> X<Resume> {
        if fail.fatal {
            return Ok(Resume::Run);
        }
        let handled = self.frames.iter().rev().any(|f| !f.handling && !matches!(f.on_error, OnErr::Off));
        let Some(mut d) = self.debugger.take() else {
            return Ok(Resume::Run);
        };
        if d.break_on_error == "none" || d.break_on_error == "unhandled" && handled {
            self.debugger = Some(d);
            return Ok(Resume::Run);
        }
        d.sequence = d.sequence.saturating_add(1);
        d.frame = self.frames.len().saturating_sub(1);
        d.targets = self.debug_targets(lines);
        let module = self.prog.modules.get(fail.module).map(|m| m.name.as_str()).unwrap_or_default();
        d.fault = Some(json!({"number":fail.err.number,"message":clipped(&fail.err.description),"module":module,"line":fail.line,"handled":handled}));
        let previous = self.err.clone();
        self.err = (fail.err.number, fail.err.description.clone(), module.to_string());
        let movement = self.debug_wait(d, "runtime-error", Some(format!("{}: {}", fail.err.number, clipped(&fail.err.description))))?;
        if !matches!(movement, Resume::Run) {
            self.err = previous;
        }
        Ok(movement)
    }
}
