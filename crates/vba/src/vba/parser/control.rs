//! Validate all procedure labels before any procedure body can execute.
use super::{Line, OnError, PResult, Stmt};
use std::collections::BTreeSet;
pub(super) fn validate_branches(body: &[Line]) -> PResult<()> {
    let mut pending = vec![body];
    let mut definitions = BTreeSet::<String>::new();
    let mut references = Vec::new();
    while let Some(lines) = pending.pop() {
        for line in lines {
            match &line.stmt {
                Stmt::Label(name) => {
                    if !definitions.insert(name.to_ascii_lowercase()) {
                        return Err((line.line, format!("Duplicate label ({name})")));
                    }
                }
                Stmt::GoTo(name) | Stmt::GoSub(name) | Stmt::ResumeLabel(name) | Stmt::OnError(OnError::GoTo(name)) => references.push((line.line, name)),
                Stmt::OnBranch { labels, .. } => references.extend(labels.iter().map(|name| (line.line, name))),
                Stmt::If { branches, otherwise } => {
                    pending.extend(branches.iter().map(|(_, body)| body.as_slice()));
                    if let Some(body) = otherwise {
                        pending.push(body);
                    }
                }
                Stmt::Select { cases, otherwise, .. } => {
                    pending.extend(cases.iter().map(|(_, body)| body.as_slice()));
                    if let Some(body) = otherwise {
                        pending.push(body);
                    }
                }
                Stmt::For { body, .. } | Stmt::ForEach { body, .. } | Stmt::Do { body, .. } | Stmt::While { body, .. } | Stmt::With { body, .. } => {
                    pending.push(body)
                }
                _ => {}
            }
        }
    }
    for (line, name) in references {
        if !definitions.contains(&name.to_ascii_lowercase()) {
            return Err((line, format!("Label not defined ({name})")));
        }
    }
    Ok(())
}
