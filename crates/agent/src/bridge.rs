//! The bridge to the open window.
//!
//! The agent runs on threads of its own and must not touch the document (it lives on the UI
//! thread). Every tool call becomes a request the UI thread answers with the app's
//! [`AgentTools`] in [`Bridge::serve`], confined to the agent folders the app passes there; the
//! answer comes back on the request's channel.

use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::Duration;

use craft_mcp::roots::Roots;
use serde_json::Value;

use crate::tools::{AgentTools, ToolResult};

/// What the agent asks of the window.
enum Ask {
    Tools,
    Call { name: String, args: Value },
}

/// The window's answer.
enum Answer {
    Tools(Vec<Value>),
    Result(ToolResult),
}

/// One request from the agent's threads, waiting for the UI thread.
struct Pending {
    ask: Ask,
    reply: Sender<Answer>,
}

/// The UI side: the requests the agent's threads wait for.
pub struct Bridge {
    calls: Receiver<Pending>,
}

/// The agent side: sends requests and waits for their answers.
#[derive(Clone)]
pub struct Remote {
    tx: Sender<Pending>,
    /// Wakes the window, which is idle between frames while the agent waits for an answer.
    wake: Arc<dyn Fn() + Send + Sync>,
}

/// A fresh pair: the UI keeps the bridge, the agent keeps the remote.
pub fn pair(wake: Arc<dyn Fn() + Send + Sync>) -> (Bridge, Remote) {
    let (tx, rx) = channel();
    (Bridge { calls: rx }, Remote { tx, wake })
}

impl Bridge {
    /// Answer every request waiting now with `tools`, each call confined to `roots` (the agent
    /// folders); how many were answered. Call it every frame while the agent works.
    pub fn serve(&self, tools: &mut dyn AgentTools, roots: &Roots) -> usize {
        let mut n = 0;
        while let Ok(pending) = self.calls.try_recv() {
            let answer = match pending.ask {
                Ask::Tools => Answer::Tools(tools.tools()),
                Ask::Call { name, args } => Answer::Result(tools.call(&name, &args, roots)),
            };
            // The agent may have stopped waiting (Stop, a time-out): nothing to tell then.
            let _ = pending.reply.send(answer);
            n += 1;
        }
        n
    }
}

impl Remote {
    /// How long one request waits for the window before giving up.
    const WAIT: Duration = Duration::from_secs(600);

    fn ask(&self, ask: Ask) -> Result<Answer, String> {
        let (reply, answer) = channel();
        self.tx.send(Pending { ask, reply }).map_err(|_| "the window closed".to_string())?;
        (self.wake)();
        answer.recv_timeout(Self::WAIT).map_err(|_| "the window did not answer in time".to_string())
    }

    /// The app's tools, as MCP lists them.
    pub fn tools(&self) -> Result<Vec<Value>, String> {
        match self.ask(Ask::Tools)? {
            Answer::Tools(t) => Ok(t),
            Answer::Result(r) => Err(r.joined_text()),
        }
    }

    /// Run one of the app's tools in the window.
    pub fn call(&self, name: &str, args: &Value) -> ToolResult {
        match self.ask(Ask::Call { name: name.to_string(), args: args.clone() }) {
            Ok(Answer::Result(r)) => r,
            Ok(Answer::Tools(_)) => ToolResult::error("the window answered another request"),
            Err(e) => ToolResult::error(e),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// Tools that remember the roots of each call.
    struct Seen(Vec<(String, Vec<std::path::PathBuf>)>);

    impl AgentTools for Seen {
        fn tools(&mut self) -> Vec<Value> {
            vec![json!({"name": "make"})]
        }

        fn call(&mut self, name: &str, _args: &Value, roots: &Roots) -> ToolResult {
            self.0.push((name.to_string(), roots.write().to_vec()));
            ToolResult::text("made")
        }
    }

    #[test]
    fn a_call_runs_in_the_window_inside_the_roots_it_is_given() {
        let dir = std::env::temp_dir().join(format!("craft-agent-bridge-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("dir");
        let roots = Roots::required(std::slice::from_ref(&dir), std::slice::from_ref(&dir)).expect("roots");
        let (bridge, remote) = pair(Arc::new(|| {}));
        let agent = std::thread::spawn(move || (remote.tools(), remote.call("make", &json!({}))));
        let mut tools = Seen(Vec::new());
        let mut served = 0;
        while served < 2 {
            served += bridge.serve(&mut tools, &roots);
            std::thread::yield_now();
        }
        let (listed, result) = agent.join().expect("agent thread");
        assert_eq!(listed.map(|t| t.len()), Ok(1));
        assert_eq!(result.first_text(), "made");
        assert_eq!(tools.0.len(), 1);
        assert!(!tools.0[0].1.is_empty(), "the call carried the agent folders");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_closed_window_fails_the_call_instead_of_hanging() {
        let (bridge, remote) = pair(Arc::new(|| {}));
        drop(bridge);
        let result = remote.call("make", &json!({}));
        assert!(result.is_error);
        assert!(result.first_text().contains("window closed"));
    }
}
